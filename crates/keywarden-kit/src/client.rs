//! Связь с keywardend из UI: блокирующий IPC уходит в фоновый пул, результат возвращается
//! в поток интерфейса. UI ничего не хранит: секреты приходят по запросу и живут в окне.

use gpui_kit::{AppContext as _, Context, Task};
use keywarden_core::ipc::{self, Client, ErrorCode, Event, Request, Response};
use keywarden_core::tr;
use std::time::Duration;

#[derive(Debug, Clone)]
pub enum CallError {
    Locked,
    WrongKey(String),
    /// нужно повторное подтверждение: PIN или мастер-пароль (`Request::Elevate`)
    NeedsAuth(String),
    Daemon(String),
    Unavailable(String),
}

impl CallError {
    pub fn message(&self) -> String {
        match self {
            Self::Locked => tr!("База заблокирована").into(),
            Self::WrongKey(m) | Self::NeedsAuth(m) | Self::Daemon(m) => m.clone(),
            Self::Unavailable(m) => tr!("keywardend недоступен: {m}", m = m),
        }
    }
}

pub type CallResult = Result<Response, CallError>;

/// Наблюдатель за запросами к демону: название запроса, ошибка (если была) и сколько шло.
/// Содержимое запросов и ответов ему не передаётся: там бывают пароли и ключи.
type Observer = fn(&'static str, Option<&str>, std::time::Duration);
static OBSERVER: std::sync::OnceLock<Observer> = std::sync::OnceLock::new();

/// Включить наблюдение (журнал приложения). Действует первый вызов.
pub fn observe(f: Observer) {
    let _ = OBSERVER.set(f);
}

pub fn blocking(req: &Request) -> CallResult {
    let started = std::time::Instant::now();
    let res = classify(ipc::call(req));
    if let Some(f) = OBSERVER.get() {
        let error = res.as_ref().err().map(|e| e.message());
        f(req.name(), error.as_deref(), started.elapsed());
    }
    res
}

/// Запрос к демону другой базы (лаунчер ищет по всем открытым).
pub fn blocking_on(profile: Option<&str>, req: &Request) -> CallResult {
    classify(Client::connect_to(profile).and_then(|mut c| c.call(req)))
}

pub use keywarden_core::ipc::start_daemon;

fn classify(r: std::io::Result<Response>) -> CallResult {
    match r {
        Ok(Response::Error {
            code: ErrorCode::Locked,
            ..
        }) => Err(CallError::Locked),
        Ok(Response::Error {
            code: ErrorCode::WrongKey,
            message,
        }) => Err(CallError::WrongKey(message)),
        Ok(Response::Error {
            code: ErrorCode::NeedsAuth,
            message,
        }) => Err(CallError::NeedsAuth(message)),
        Ok(Response::Error { message, .. }) => Err(CallError::Daemon(message)),
        Ok(r) => Ok(r),
        Err(e) => Err(CallError::Unavailable(e.to_string())),
    }
}

/// Запрос к демону; `done` вызывается в потоке UI с доступом к view.
pub fn call<T: 'static>(
    cx: &mut Context<T>,
    req: Request,
    done: impl FnOnce(&mut T, CallResult, &mut Context<T>) + 'static,
) -> Task<()> {
    cx.spawn(async move |this, cx| {
        let res = cx.background_spawn(async move { blocking(&req) }).await;
        let _ = this.update(cx, |view, cx| done(view, res, cx));
    })
}

/// Запрос к демону базы `profile` (None: текущая); `done` в потоке UI.
pub fn call_on<T: 'static>(
    cx: &mut Context<T>,
    profile: Option<String>,
    req: Request,
    done: impl FnOnce(&mut T, CallResult, &mut Context<T>) + 'static,
) -> Task<()> {
    cx.spawn(async move |this, cx| {
        let res = cx
            .background_spawn(async move {
                match profile {
                    Some(p) => blocking_on(Some(&p), &req),
                    None => blocking(&req),
                }
            })
            .await;
        let _ = this.update(cx, |view, cx| done(view, res, cx));
    })
}

/// Поток событий демона (блокировка, правки, слияние). Переподключается сам.
pub fn subscribe<T: 'static>(
    cx: &mut Context<T>,
    on: impl Fn(&mut T, Event, &mut Context<T>) + 'static,
) -> Task<()> {
    cx.spawn(async move |this, cx| {
        loop {
            let conn = cx
                .background_spawn(async {
                    let mut c = Client::connect()?;
                    c.call(&Request::Subscribe)?;
                    c.set_read_timeout(None)?;
                    Ok::<_, std::io::Error>(c)
                })
                .await;
            if let Ok(mut client) = conn {
                loop {
                    let (c, r) = cx
                        .background_spawn(async move {
                            let r = client.read();
                            (client, r)
                        })
                        .await;
                    client = c;
                    match r {
                        Ok(Response::Event(e)) => {
                            if this.update(cx, |v, cx| on(v, e, cx)).is_err() {
                                return; // окно закрыто
                            }
                        }
                        Ok(_) => {}
                        Err(_) => break,
                    }
                }
            }
            cx.background_executor().timer(Duration::from_secs(2)).await;
        }
    })
}

/// То же, что `call`, но с доступом к окну (фокус, значения полей ввода).
pub fn call_in<T: 'static>(
    window: &mut gpui_kit::Window,
    cx: &mut Context<T>,
    req: Request,
    done: impl FnOnce(&mut T, CallResult, &mut gpui_kit::Window, &mut Context<T>) + 'static,
) -> Task<()> {
    cx.spawn_in(window, async move |this, cx| {
        let res = cx.background_spawn(async move { blocking(&req) }).await;
        let _ = this.update_in(cx, |view, window, cx| done(view, res, window, cx));
    })
}
