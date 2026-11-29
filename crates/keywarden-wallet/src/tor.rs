//! Tor внутри приложения (Arti): отдельного `tor` в системе не нужно.
//!
//! Весь выход кошелька в сеть идёт через этот модуль. Прямого пути нет: пока Tor не поднялся,
//! HTTP-клиента просто не существует. Наружу торчит только SOCKS на 127.0.0.1 со случайным
//! паролем, чтобы соседние программы не ходили через наш Tor.

use arti_client::config::TorClientConfigBuilder;
use arti_client::{IsolationToken, StreamPrefs, TorClient};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

#[derive(Clone, PartialEq)]
pub enum Status {
    Starting,
    Ready,
    Failed(String),
}

struct Shared {
    status: Status,
    /// меняется по «новой личности»: все следующие запросы идут новыми цепочками
    identity: u64,
    /// socks5://kw:ПАРОЛЬ@127.0.0.1:ПОРТ
    proxy: Option<String>,
}

pub struct Tor(Mutex<Shared>);

impl Tor {
    pub fn start() -> Arc<Self> {
        let tor = Arc::new(Self(Mutex::new(Shared {
            status: Status::Starting,
            identity: 0,
            proxy: None,
        })));
        let shared = tor.clone();
        let spawned = std::thread::Builder::new()
            .name("tor".into())
            .spawn(move || {
                let run = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build()
                    .map_err(|e| e.to_string())
                    .and_then(|rt| rt.block_on(run(&shared)));
                if let Err(e) = run {
                    tracing::warn!("Tor не поднялся: {e}");
                    shared.lock().status = Status::Failed(e);
                }
            });
        if let Err(e) = spawned {
            tor.lock().status = Status::Failed(e.to_string());
        }
        tor
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Shared> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn status(&self) -> Status {
        self.lock().status.clone()
    }

    /// Новая личность: прежние цепочки больше не используются.
    pub fn new_identity(&self) {
        self.lock().identity += 1;
    }

    pub fn ready(&self) -> bool {
        self.lock().status == Status::Ready
    }

    /// HTTP-клиент, который ходит только через Tor. `None`, пока Tor не поднялся.
    /// Запросы с разным `isolate` идут разными цепочками и выходят в сеть с разных адресов:
    /// сервер не может связать их между собой.
    pub fn agent(&self, isolate: &str) -> Option<ureq::Agent> {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        isolate.hash(&mut h);
        let proxy =
            self.lock()
                .proxy
                .as_deref()?
                .replacen("kw:", &format!("{:016x}:", h.finish()), 1);
        Some(
            ureq::AgentBuilder::new()
                .proxy(ureq::Proxy::new(proxy).ok()?)
                // цепочка либо отвечает быстро, либо её проще заменить другой
                .timeout(Duration::from_secs(25))
                // как у обычной консольной программы: по заголовку кошелёк не узнать
                .user_agent("curl/8.5.0")
                .build(),
        )
    }
}

async fn run(shared: &Tor) -> Result<(), String> {
    let base = |d: Option<std::path::PathBuf>| {
        d.map(|d| d.join("keywarden-wallet").join("tor"))
            .ok_or("не найден каталог пользователя")
    };
    let config = TorClientConfigBuilder::from_directories(
        base(dirs::data_local_dir())?,
        base(dirs::cache_dir())?,
    )
    .build()
    .map_err(|e| e.to_string())?;
    let tor = TorClient::create_bootstrapped(config)
        .await
        .map_err(|e| e.to_string())?;
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let password = format!("{:032x}", rand::random::<u128>());
    {
        let mut s = shared.lock();
        s.proxy = Some(format!("socks5://kw:{password}@127.0.0.1:{port}"));
        s.status = Status::Ready;
    }
    let password: Arc<str> = password.into();
    let circuits: Circuits = Arc::default();
    loop {
        let (socket, _) = listener.accept().await.map_err(|e| e.to_string())?;
        let (tor, password, circuits) = (tor.clone(), password.clone(), circuits.clone());
        tokio::spawn(async move {
            if let Err(e) = serve(socket, tor, &password, &circuits).await {
                tracing::debug!("SOCKS: {e}");
            }
        });
    }
}

/// Имя пользователя SOCKS -> своя цепочка Tor (как IsolateSOCKSAuth у обычного tor).
type Circuits = Arc<Mutex<HashMap<Vec<u8>, IsolationToken>>>;

/// Одно соединение SOCKS5 (RFC 1928 и 1929): только CONNECT и только с нашим паролем.
/// Имя узла уходит в Tor как есть: DNS мимо Tor не спрашивается.
async fn serve<R: tor_rtcompat::Runtime>(
    mut s: TcpStream,
    tor: impl std::ops::Deref<Target = TorClient<R>>,
    password: &str,
    circuits: &Circuits,
) -> std::io::Result<()> {
    let bad = |m: &str| std::io::Error::new(std::io::ErrorKind::InvalidData, m.to_string());
    let mut two = [0u8; 2];
    s.read_exact(&mut two).await?;
    if two[0] != 5 {
        return Err(bad("не SOCKS5"));
    }
    let mut methods = vec![0u8; two[1] as usize];
    s.read_exact(&mut methods).await?;
    if !methods.contains(&2) {
        s.write_all(&[5, 0xff]).await?;
        return Err(bad("клиент без пароля"));
    }
    s.write_all(&[5, 2]).await?;
    s.read_exact(&mut two).await?;
    let mut user = vec![0u8; two[1] as usize];
    s.read_exact(&mut user).await?;
    let mut len = [0u8; 1];
    s.read_exact(&mut len).await?;
    let mut pass = vec![0u8; len[0] as usize];
    s.read_exact(&mut pass).await?;
    if pass != password.as_bytes() {
        s.write_all(&[1, 1]).await?;
        return Err(bad("неверный пароль"));
    }
    s.write_all(&[1, 0]).await?;
    let mut head = [0u8; 4];
    s.read_exact(&mut head).await?;
    let host = match head[3] {
        1 => {
            let mut a = [0u8; 4];
            s.read_exact(&mut a).await?;
            std::net::Ipv4Addr::from(a).to_string()
        }
        3 => {
            s.read_exact(&mut len).await?;
            let mut name = vec![0u8; len[0] as usize];
            s.read_exact(&mut name).await?;
            String::from_utf8(name).map_err(|_| bad("имя узла"))?
        }
        4 => {
            let mut a = [0u8; 16];
            s.read_exact(&mut a).await?;
            std::net::Ipv6Addr::from(a).to_string()
        }
        _ => return Err(bad("вид адреса")),
    };
    s.read_exact(&mut two).await?;
    let port = u16::from_be_bytes(two);
    let reply = |code: u8| [5, code, 0, 1, 0, 0, 0, 0, 0, 0];
    if head[1] != 1 {
        s.write_all(&reply(7)).await?;
        return Err(bad("только CONNECT"));
    }
    let token = {
        let mut map = circuits.lock().unwrap_or_else(|p| p.into_inner());
        // старые имена больше не придут: карта не должна расти без конца
        if map.len() > 4096 {
            map.clear();
        }
        *map.entry(user).or_insert_with(IsolationToken::new)
    };
    let mut prefs = StreamPrefs::new();
    prefs.set_isolation(token);
    match tor.connect_with_prefs((host.as_str(), port), &prefs).await {
        Ok(mut stream) => {
            s.write_all(&reply(0)).await?;
            // обрыв при закрытии соединения ошибкой не считаем
            let _ = tokio::io::copy_bidirectional(&mut s, &mut stream).await;
            Ok(())
        }
        Err(e) => {
            tracing::debug!("Tor не соединил с {host}:{port}: {e}");
            s.write_all(&reply(5)).await?;
            Ok(())
        }
    }
}
