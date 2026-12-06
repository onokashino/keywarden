//! Окно кошелька: состояние и действия. Отрисовка в `shell`, `network`, `settings`, `create`
//! и `seed`.

use crate::chains::{self, Found};
use crate::config::Config;
use crate::create::Create;
use crate::seed::SeedView;
use crate::settings::SettingsForm;
use crate::storage::TransferForm;
use crate::tor::{Status, Tor};
use crate::unlock::UnlockForm;
use gpui_kit::*;
use keywarden_core::ipc::{Prefs, Request, Response};
use keywarden_core::model::{EntryKind, EntrySummary};
use keywarden_core::search::Filter;
use keywarden_core::tr;
use keywarden_core::wallet_derive::{Coin, parse_xpub};
use keywarden_kit::client::{self, CallError};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

actions!(
    wallet,
    [
        NextNetwork,
        PrevNetwork,
        Back,
        NextWallet,
        PrevWallet,
        Refresh,
        CopyAddress,
        OpenSettings,
        Search,
        Overview,
        OpenJournal,
        NewWallet,
        ToggleBalances,
        ShowSeed,
        Confirm,
        ToggleTestnet,
        OpenAsset,
        NextSection,
        OpenGuide
    ]
);
pub(crate) const CONTEXT: &str = "Wallet";

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("down", NextNetwork, Some(CONTEXT)),
        KeyBinding::new("right", NextNetwork, Some(CONTEXT)),
        KeyBinding::new("left", PrevNetwork, Some(CONTEXT)),
        KeyBinding::new("enter", OpenAsset, Some(CONTEXT)),
        KeyBinding::new("tab", NextSection, Some(CONTEXT)),
        // из поля ввода Tab уходит в форму: вкладки листает и Ctrl+Tab
        KeyBinding::new("ctrl-tab", NextSection, Some(CONTEXT)),
        KeyBinding::new("ctrl-tab", NextSection, Some("WalletForm")),
        KeyBinding::new("up", PrevNetwork, Some(CONTEXT)),
        KeyBinding::new("escape", Back, Some(CONTEXT)),
        KeyBinding::new("alt-down", NextWallet, Some(CONTEXT)),
        KeyBinding::new("alt-up", PrevWallet, Some(CONTEXT)),
        KeyBinding::new("ctrl-r", Refresh, Some(CONTEXT)),
        KeyBinding::new("ctrl-c", CopyAddress, Some(CONTEXT)),
        KeyBinding::new("ctrl-,", OpenSettings, Some(CONTEXT)),
        KeyBinding::new("ctrl-k", Search, Some(CONTEXT)),
        KeyBinding::new("ctrl-k", Search, Some("WalletForm")),
        KeyBinding::new("ctrl-shift-a", Overview, Some(CONTEXT)),
        KeyBinding::new("ctrl-l", OpenJournal, Some(CONTEXT)),
        KeyBinding::new("ctrl-l", OpenJournal, Some("WalletForm")),
        KeyBinding::new("up", PrevNetwork, Some("WalletForm")),
        KeyBinding::new("down", NextNetwork, Some("WalletForm")),
        KeyBinding::new("ctrl-n", NewWallet, Some(CONTEXT)),
        KeyBinding::new("ctrl-h", ToggleBalances, Some(CONTEXT)),
        KeyBinding::new("ctrl-shift-r", ShowSeed, Some(CONTEXT)),
        KeyBinding::new("ctrl-t", ToggleTestnet, Some(CONTEXT)),
        KeyBinding::new("f1", OpenGuide, Some(CONTEXT)),
        KeyBinding::new("escape", Back, Some("WalletForm")),
        KeyBinding::new("enter", Confirm, Some("WalletForm")),
    ]);
}

pub(crate) enum State {
    Loading,
    Locked,
    Unavailable(String),
    Ready,
}

/// Открытое по аккаунту в одной сети.
#[derive(Clone)]
pub(crate) struct Account {
    pub xpub: Option<String>,
    /// отпечаток корневого ключа: по нему Keywarden узнаёт свои входы в переводе
    pub fingerprint: String,
    pub address: String,
    pub path: String,
    /// в записи нет сид-фразы: смотреть можно, подписывать нечем
    pub watch: bool,
    /// в записи приватный ключ одного адреса: адрес один, подписывать можно
    pub key: bool,
    /// без xpub (наблюдение или отдельный ключ): адреса сети из записи
    pub addresses: Vec<String>,
}

pub(crate) enum Balance {
    /// ждём Tor или ответ Keywarden
    Waiting,
    Loading,
    Ready(Found),
    Failed(String),
}

pub(crate) struct Network {
    pub coin: Coin,
    pub account: Option<Result<Account, String>>,
    /// Solana: адреса счетов по номерам (у неё нет открытого ключа аккаунта)
    pub solana: BTreeMap<u32, String>,
    pub balance: Balance,
    /// сколько адресов уже проверено в идущем обходе
    pub progress: Arc<chains::Progress>,
    /// операции кошелька в этой сети; загружаются, когда открывают историю
    pub history: Option<Result<Vec<crate::history::Entry>, String>>,
    /// связи адресов по этой истории: считаются один раз при загрузке, а не на каждый кадр
    pub links: crate::history::Links,
    /// то же у сетей со счетами: изменения баланса адресов
    pub activity: Option<Result<Vec<crate::activity::Move>, String>>,
    /// токены адреса; загружаются, когда открывают вкладку
    pub tokens: Option<Result<crate::tokens::Held, String>>,
    /// номер запроса по этой сети: ответ на прошлые настройки сети отбрасывается
    pub generation: u64,
}

pub(crate) enum Page {
    Wallet,
    Settings(SettingsForm),
    Create(Create),
    Seed(SeedView),
    Guide,
    /// сводка по всем кошелькам
    Overview,
    /// журнал запросов и событий
    Journal,
    Transfer(TransferForm),
}

/// По стольку строк истории показывается за раз.
pub(crate) const ROWS_STEP: usize = 100;

pub struct WalletWindow {
    pub(crate) state: State,
    pub(crate) wallets: Vec<EntrySummary>,
    pub(crate) selected: Option<String>,
    /// кошелёк, который надо открыть, как только он появится в списке (только что создан)
    pub(crate) want: Option<String>,
    pub(crate) networks: Vec<Network>,
    /// сеть под курсором на главной и открытая на странице сети
    pub(crate) coin: Coin,
    /// открыта страница сети, а не главная с карточками
    /// вкладка страницы сети: получение, адреса
    pub(crate) section: usize,
    /// раскрыты редкие настройки сети: вид адреса и счёт
    pub(crate) advanced: bool,
    /// форма перевода открытой сети
    pub(crate) send: Option<crate::sendui::SendForm>,
    /// то же для Ethereum и BNB: там перевод устроен иначе (счёт, а не монеты)
    pub(crate) evm: Option<crate::evmui::EvmForm>,
    /// и для Solana: простой перевод монеты со счёта
    pub(crate) acct: Option<crate::acctui::AcctForm>,
    /// вкладка списка адресов: 0 приём, 1 сдача
    pub(crate) tab: u32,
    /// адрес приёма, выбранный человеком вместо первого свободного
    pub(crate) receive_at: Option<u32>,
    /// сколько строк истории показано: длинный список целиком тормозил бы каждый кадр
    pub(crate) rows_shown: usize,
    /// цвет и значок каждого кошелька (из его записи) и открыт ли их выбор
    pub(crate) looks: std::collections::HashMap<String, crate::sidebar::Look>,
    pub(crate) look_edit: bool,
    /// показывать в меню и пустые сети
    pub(crate) show_empty: bool,
    /// сдвиг холста графа связей и перетаскивание: откуда начали и какой был сдвиг
    pub(crate) flow_pan: Point<Pixels>,
    pub(crate) flow_drag: Option<(Point<Pixels>, Point<Pixels>)>,
    /// адреса других своих кошельков в открытой сети: адрес -> запись кошелька. По ним граф
    /// связей узнаёт перевод самому себе. Второе поле: для какой сети и режима собрано
    pub(crate) elsewhere: std::collections::HashMap<String, String>,
    pub(crate) elsewhere_for: Option<(Coin, bool, u64)>,
    /// метки своих адресов: (сеть, адрес) -> метка; поле правки метки и поиск по адресам
    pub(crate) labels: std::collections::HashMap<(String, String), String>,
    /// сеть сменили при открытой вкладке: при следующем кадре вкладка открывается заново
    pub(crate) section_stale: bool,
    /// вкладка «Подпись»
    pub(crate) sign: Option<crate::signui::SignForm>,
    /// вкладка «Обмен»
    pub(crate) swap: Option<crate::swapui::SwapForm>,
    /// в прошлом кадре был открыт поиск: после его закрытия фокус возвращается окну
    pub(crate) had_search: bool,
    pub(crate) token_input: Option<Entity<gpui_kit::component::input::InputState>>,
    pub(crate) token_busy: bool,
    pub(crate) token_error: Option<String>,
    pub(crate) token_clear: bool,
    pub(crate) label_edit: Option<(String, Entity<gpui_kit::component::input::InputState>)>,
    pub(crate) addr_query: Option<Entity<gpui_kit::component::input::InputState>>,
    /// адресаты открытого кошелька и поле с именем нового
    pub(crate) contacts: Vec<crate::contacts::Contact>,
    pub(crate) contact_name: Option<Entity<gpui_kit::component::input::InputState>>,
    /// правка сервера прямо на странице сети: сеть и поле с адресом
    /// открытое окно выбора сервера сети
    pub(crate) server_pick: Option<crate::serverui::ServerPick>,
    /// запрос платежа: сеть и поле с суммой, которая попадёт в QR вместе с адресом
    pub(crate) ask: Option<(Coin, Entity<gpui_kit::component::input::InputState>)>,
    pub(crate) copied: Option<String>,
    /// короткое сообщение внизу окна и его номер (по нему оно само гаснет)
    pub(crate) toast: Option<(String, u64)>,
    /// окно скрыто от записи экрана; None: ещё не спрашивали
    pub(crate) capture: std::cell::Cell<Option<bool>>,
    pub(crate) page: Page,
    /// форма разблокировки: живёт, пока база закрыта
    pub(crate) unlock: Option<UnlockForm>,
    pub(crate) config: Config,
    /// настройки Keywarden на этом компьютере: задан ли PIN, PIN перед переводом
    pub(crate) prefs: Option<Prefs>,
    /// номер выбора: ответы на прошлый выбор не должны попасть в текущий
    pub(crate) epoch: u64,
    pub(crate) tor: Arc<Tor>,
    pub(crate) tor_status: Status,
    /// когда последний раз менялась личность Tor и обновлялись балансы (для расписания)
    pub(crate) rotated: std::time::Instant,
    /// курсы монет: в каких деньгах, сами цены и когда спрашивали
    pub(crate) rates: Option<(String, crate::rates::Rates, std::time::Instant)>,
    pub(crate) rates_loading: bool,
    /// балансы кошельков, которые уже открывали (кошелёк и режим сети -> сеть -> сумма):
    /// для сводки, только в памяти
    pub(crate) seen:
        std::collections::HashMap<(String, bool), std::collections::HashMap<Coin, u128>>,
    /// поиск по всему кошельку: поле ввода и выбранная строка
    pub(crate) search: Option<Entity<gpui_kit::component::input::InputState>>,
    pub(crate) search_at: usize,
    /// окно журнала, если открыто
    pub(crate) journal: Option<Entity<crate::journal::JournalWindow>>,
    pub(crate) refreshed: std::time::Instant,
    /// время последнего ответа сети, «14:03»
    pub(crate) updated: Option<String>,
    pub(crate) focus: FocusHandle,
    /// фокус только что отдан полю ввода, которого ещё нет на экране: кадр его не трогаем
    pub(crate) input_focused: bool,
    pub(crate) tasks: Vec<Task<()>>,
    /// подписка на события текущего хранилища; при смене хранилища заменяется
    pub(crate) events: Option<Task<()>>,
}

/// Адреса счёта сети с одним адресом на счёт (Ethereum, BNB, TRON): первые `count`.
fn derive_listed(xpub: &str, coin: Coin, count: u32, test: bool) -> Option<Vec<String>> {
    let key = parse_xpub(xpub).ok()?;
    (0..count)
        .map(|i| {
            key.address_on(coin, chains::script(coin, ""), 0, i, test)
                .ok()
        })
        .collect()
}

impl WalletWindow {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            state: State::Loading,
            wallets: vec![],
            selected: None,
            want: None,
            networks: vec![],
            coin: Coin::Btc,
            section: 0,
            advanced: false,
            send: None,
            evm: None,
            acct: None,
            tab: 0,
            receive_at: None,
            rows_shown: ROWS_STEP,
            looks: Default::default(),
            look_edit: false,
            show_empty: false,
            flow_pan: Default::default(),
            flow_drag: None,
            elsewhere: Default::default(),
            elsewhere_for: None,
            labels: Default::default(),
            section_stale: false,
            sign: None,
            swap: None,
            had_search: false,
            token_input: None,
            token_busy: false,
            token_error: None,
            token_clear: false,
            label_edit: None,
            addr_query: None,
            contacts: vec![],
            contact_name: None,
            server_pick: None,
            ask: None,
            copied: None,
            toast: None,
            capture: Default::default(),
            page: Page::Wallet,
            unlock: None,
            config: Config::load(),
            prefs: None,
            epoch: 0,
            tor: Tor::start(),
            tor_status: Status::Starting,
            rotated: std::time::Instant::now(),
            rates: None,
            rates_loading: false,
            seen: Default::default(),
            search: None,
            search_at: 0,
            journal: None,
            refreshed: std::time::Instant::now(),
            updated: None,
            focus: cx.focus_handle(),
            input_focused: false,
            tasks: vec![],
            events: None,
        };
        // Tor поднимается в своём потоке: следим за ним и начинаем запросы, как только готов
        this.tasks.push(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(400))
                    .await;
                let alive = this.update(cx, |this, cx| {
                    let now = this.tor.status();
                    if now != this.tor_status {
                        this.tor_status = now;
                        this.fetch_all(false, cx);
                        cx.notify();
                    }
                    this.on_schedule(cx);
                    // пока идёт обход, счётчик проверенных адресов на экране должен расти
                    if this
                        .networks
                        .iter()
                        .any(|n| matches!(n.balance, Balance::Loading))
                    {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    return;
                }
            }
        }));
        // отладочная сборка следит за собой: поток окна не должен замирать
        #[cfg(debug_assertions)]
        this.tasks.push(cx.spawn(async move |_, cx| {
            let mut last = std::time::Instant::now();
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let gap = last.elapsed();
                if gap > Duration::from_millis(250) {
                    tracing::warn!("поток окна молчал {gap:?}");
                }
                last = std::time::Instant::now();
            }
        }));
        this.connect(cx);
        this
    }

    /// Расписание из настроек: смена личности Tor и обновление балансов.
    fn on_schedule(&mut self, cx: &mut Context<Self>) {
        if !self.tor.ready() || !matches!(self.state, State::Ready) {
            return;
        }
        let due = |since: std::time::Instant, minutes: u64| {
            minutes > 0 && since.elapsed() >= Duration::from_secs(minutes * 60)
        };
        if due(self.rotated, self.config.tor_rotate_minutes) {
            self.rotated = std::time::Instant::now();
            self.tor.new_identity();
        }
        if due(self.refreshed, self.config.refresh_minutes) {
            self.fetch_all(true, cx);
        }
        self.load_rates(cx);
    }

    /// Спросить курсы, если их показ включён, а те, что есть, не в тех деньгах или старше
    /// десяти минут. В тестовых сетях монеты ничего не стоят: там курсы не нужны.
    fn load_rates(&mut self, cx: &mut Context<Self>) {
        let fiat = self.config.fiat.clone();
        if fiat.is_empty() || self.config.testnet || self.rates_loading {
            return;
        }
        let fresh = matches!(&self.rates, Some((f, _, at))
            if *f == fiat && at.elapsed() < Duration::from_secs(600));
        if fresh {
            return;
        }
        self.rates_loading = true;
        let tor = self.tor.clone();
        self.tasks.push(cx.spawn(async move |this, cx| {
            let asked = fiat.clone();
            let rates = cx
                .background_spawn(async move { crate::rates::load(&*tor, &asked) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.rates_loading = false;
                match rates {
                    Ok(r) => this.rates = Some((fiat, r, std::time::Instant::now())),
                    // не вышло: прежние курсы остаются, следующая попытка через минуту
                    Err(e) => {
                        tracing::debug!("курсы: {e}");
                        let now = std::time::Instant::now();
                        let stale = now.checked_sub(Duration::from_secs(540)).unwrap_or(now);
                        this.rates = Some(match this.rates.take() {
                            Some((f, r, _)) if f == fiat => (f, r, stale),
                            _ => (fiat, Default::default(), stale),
                        });
                    }
                }
                cx.notify();
            });
        }));
    }

    /// Стоимость суммы в обычных деньгах. `None`: показ выключен, тестовая сеть, балансы
    /// скрыты или курса ещё нет.
    pub(crate) fn fiat(&self, units: u128, coin: Coin) -> Option<String> {
        if self.config.testnet || self.config.hide_balances || self.config.fiat.is_empty() {
            return None;
        }
        let (fiat, rates, _) = self.rates.as_ref()?;
        if *fiat != self.config.fiat {
            return None;
        }
        let price = rates.get(&coin)?;
        Some(crate::rates::text(
            units,
            chains::decimals(coin),
            *price,
            fiat,
        ))
    }

    /// Сколько стоят монеты всех сетей открытого кошелька (без токенов).
    pub(crate) fn fiat_total(&self) -> Option<String> {
        if self.config.testnet || self.config.hide_balances || self.config.fiat.is_empty() {
            return None;
        }
        let (fiat, rates, _) = self.rates.as_ref()?;
        if *fiat != self.config.fiat || rates.is_empty() {
            return None;
        }
        let mut total = 0.0;
        for n in &self.networks {
            if let (Balance::Ready(f), Some(price)) = (&n.balance, rates.get(&n.coin)) {
                total += f.units as f64 / 10f64.powi(chains::decimals(n.coin) as i32) * price;
            }
        }
        // та же запись суммы, что и у одной сети: считаем в сотых долях
        Some(crate::rates::text(
            (total * 100.0).round() as u128,
            2,
            1.0,
            fiat,
        ))
    }

    pub(crate) fn load(&mut self, cx: &mut Context<Self>) {
        let req = Request::Search {
            query: String::new(),
            limit: 500,
            filter: Filter {
                kind: Some(EntryKind::CryptoWallet),
                ..Default::default()
            },
        };
        self.tasks.push(client::call(cx, req, |this, res, cx| {
            match res {
                Ok(Response::Entries { entries }) => {
                    this.state = State::Ready;
                    // вместе с формой уходит и набранный в ней пароль
                    this.unlock = None;
                    this.wallets = entries;
                    this.load_looks(cx);
                    let current = this
                        .want
                        .clone()
                        .or_else(|| this.selected.clone())
                        .filter(|id| this.wallets.iter().any(|w| &w.id == id));
                    if current.is_some() && current == this.want {
                        this.want = None;
                    }
                    match current.or_else(|| this.wallets.first().map(|w| w.id.clone())) {
                        // тот же кошелёк после правки базы: балансы заново не спрашиваем
                        Some(id) if this.selected.as_deref() == Some(id.as_str()) => {}
                        Some(id) => this.select(id, cx),
                        None => {
                            this.selected = None;
                            this.networks.clear();
                        }
                    }
                }
                Ok(_) => {}
                Err(CallError::Locked) => {
                    this.state = State::Locked;
                    this.selected = None;
                    this.networks.clear();
                    // фраза и формы не переживают блокировку
                    this.page = Page::Wallet;
                    this.epoch += 1;
                }
                Err(e) => this.state = State::Unavailable(e.message()),
            }
            cx.notify();
        }));
        self.tasks.push(client::call(
            cx,
            Request::Prefs { set: None },
            |this, res, cx| {
                if let Ok(Response::Prefs { prefs }) = res {
                    this.prefs = Some(*prefs);
                    cx.notify();
                }
            },
        ));
    }

    pub(crate) fn wallet_title(&self) -> String {
        self.wallets
            .iter()
            .find(|w| Some(w.id.as_str()) == self.selected.as_deref())
            .map(|w| w.title.clone())
            .unwrap_or_default()
    }

    pub(crate) fn visible(&self, coin: Coin) -> bool {
        !self.config.hidden.iter().any(|h| h == coin.id())
            && (!self.config.testnet || chains::test_network(coin).is_some())
    }

    /// Перейти в тестовые сети или обратно: адреса и балансы там другие.
    pub(crate) fn set_testnet(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.config.testnet == on {
            return;
        }
        self.config.testnet = on;
        self.config.save();
        self.send = None;
        self.evm = None;
        self.acct = None;
        self.epoch += 1;
        self.receive_at = None;
        self.copied = None;
        self.rebuild_networks(cx);
    }

    pub(crate) fn network(&self, coin: Coin) -> Option<&Network> {
        self.networks.iter().find(|n| n.coin == coin)
    }

    fn network_mut(&mut self, coin: Coin) -> Option<&mut Network> {
        self.networks.iter_mut().find(|n| n.coin == coin)
    }

    pub(crate) fn select(&mut self, id: String, cx: &mut Context<Self>) {
        self.epoch += 1;
        self.selected = Some(id);
        self.page = Page::Wallet;
        self.send = None;
        self.evm = None;
        self.acct = None;
        self.copied = None;
        self.receive_at = None;
        self.tab = 0;
        self.contact_name = None;
        self.label_edit = None;
        self.look_edit = false;
        self.load_contacts(cx);
        self.rebuild_networks(cx);
    }

    /// Собрать список сетей заново (выбран кошелёк или изменился набор показываемых сетей).
    pub(crate) fn rebuild_networks(&mut self, cx: &mut Context<Self>) {
        self.networks = Coin::ALL
            .into_iter()
            .filter(|c| self.visible(*c))
            .map(|coin| Network {
                coin,
                account: None,
                solana: BTreeMap::new(),
                balance: Balance::Waiting,
                progress: Arc::default(),
                history: None,
                links: Default::default(),
                activity: None,
                tokens: None,
                generation: 0,
            })
            .collect();
        if self.network(self.coin).is_none() {
            self.coin = self.networks.first().map_or(Coin::Btc, |n| n.coin);
        }
        for coin in self.networks.iter().map(|n| n.coin).collect::<Vec<_>>() {
            self.request_account(coin, cx);
        }
        cx.notify();
    }

    /// Спросить у Keywarden открытое по сети: с выбранным видом адреса и номером счёта.
    pub(crate) fn request_account(&mut self, coin: Coin, cx: &mut Context<Self>) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        let prefs = self.config.coin(&id, coin.id());
        let epoch = self.epoch;
        let Some(n) = self.network_mut(coin) else {
            return;
        };
        n.account = None;
        n.solana.clear();
        n.balance = Balance::Waiting;
        n.history = None;
        n.activity = None;
        n.tokens = None;
        n.generation += 1;
        let generation = n.generation;
        // у Solana каждый адрес это отдельный счёт: спрашиваем столько, сколько показываем
        let accounts: Vec<u32> = if coin == Coin::Sol {
            (0..prefs.addresses.max(1)).collect()
        } else {
            vec![prefs.account]
        };
        for account in accounts {
            let req = Request::WalletAccount {
                id: id.clone(),
                coin: coin.id().into(),
                network: if self.config.testnet {
                    "testnet"
                } else {
                    "bitcoin"
                }
                .into(),
                script: chains::script_id(chains::script(coin, &prefs.script)).into(),
                account,
            };
            self.tasks.push(client::call(cx, req, move |this, res, cx| {
                if this.epoch != epoch
                    || this.network(coin).map(|n| n.generation) != Some(generation)
                {
                    return;
                }
                let account_reply = match res {
                    Ok(Response::WalletAccount {
                        xpub,
                        address,
                        path,
                        fingerprint,
                        watch,
                    }) => Ok(Account {
                        xpub,
                        fingerprint,
                        address,
                        path,
                        addresses: watch
                            .as_ref()
                            .map(|w| w.addresses.clone())
                            .unwrap_or_default(),
                        key: watch.as_ref().is_some_and(|w| w.key),
                        watch: watch.as_ref().is_some_and(|w| !w.key),
                    }),
                    Ok(_) => Err(tr!("неожиданный ответ Keywarden").into()),
                    Err(e) => Err(e.message()),
                };
                if let Some(n) = this.network_mut(coin) {
                    if let Ok(a) = &account_reply {
                        n.solana.insert(account, a.address.clone());
                    }
                    if coin != Coin::Sol || account == 0 || account_reply.is_err() {
                        n.account = Some(account_reply);
                    }
                }
                this.fetch(coin, false, cx);
                cx.notify();
            }));
        }
        cx.notify();
    }

    /// Адреса сети с одним адресом на счёт. `None`: ещё не всё пришло от Keywarden.
    pub(crate) fn listed(&self, n: &Network) -> Option<Vec<String>> {
        let Some(Ok(account)) = &n.account else {
            return None;
        };
        // наблюдение за адресами: их список дан записью, выводить его не из чего
        if (account.watch || account.key) && account.xpub.is_none() {
            return Some(account.addresses.clone());
        }
        let id = self.selected.as_deref()?;
        let count = self.config.coin(id, n.coin.id()).addresses.max(1);
        if n.coin == Coin::Sol {
            return (0..count).map(|i| n.solana.get(&i).cloned()).collect();
        }
        // адреса уже посчитаны обходом сети: вывод из ключа небыстрый, в потоке окна ему не место
        if let Balance::Ready(f) = &n.balance
            && f.addresses.len() == count as usize
        {
            return Some(f.addresses.iter().map(|a| a.address.clone()).collect());
        }
        derive_listed(account.xpub.as_deref()?, n.coin, count, self.config.testnet)
    }

    pub(crate) fn fetch_all(&mut self, again: bool, cx: &mut Context<Self>) {
        if again {
            self.refreshed = std::time::Instant::now();
        }
        for coin in self.networks.iter().map(|n| n.coin).collect::<Vec<_>>() {
            self.fetch(coin, again, cx);
        }
    }

    /// Спросить баланс сети. `again`: спросить, даже если ответ уже есть.
    pub(crate) fn fetch(&mut self, coin: Coin, again: bool, cx: &mut Context<Self>) {
        if !self.tor.ready() {
            return;
        }
        let Some(id) = self.selected.clone() else {
            return;
        };
        let Some(n) = self.network(coin) else {
            return;
        };
        let Some(Ok(account)) = n.account.clone() else {
            return;
        };
        match n.balance {
            Balance::Loading => return,
            Balance::Ready(_) | Balance::Failed(_) if !again => return,
            _ => {}
        }
        // адреса сетей с одним адресом на счёт выводятся из ключа уже в фоновой задаче:
        // в потоке окна это заметная пауза
        let count = self.config.coin(&id, coin.id()).addresses.max(1);
        let solana: Option<Vec<String>> = (0..count).map(|i| n.solana.get(&i).cloned()).collect();
        if coin == Coin::Sol && solana.is_none() {
            return;
        }
        let kind = chains::script(coin, &self.config.coin(&id, coin.id()).script);
        let test = self.config.testnet;
        let server = self
            .config
            .servers
            .get(&chains::server_key(coin, test))
            .cloned()
            .unwrap_or_else(|| chains::default_server(coin, test).into());
        let mut generation = 0;
        let progress: Arc<chains::Progress> = Arc::default();
        if let Some(n) = self.network_mut(coin) {
            n.balance = Balance::Loading;
            n.progress = progress.clone();
            generation = n.generation;
        }
        let tor = self.tor.clone();
        let epoch = self.epoch;
        self.tasks.push(cx.spawn(async move |this, cx| {
            let found = cx
                .background_spawn(async move {
                    let addresses = if chains::many_addresses(coin) {
                        vec![]
                    } else if coin == Coin::Sol {
                        solana.unwrap_or_default()
                    } else if (account.watch || account.key) && account.xpub.is_none() {
                        // наблюдение или отдельный ключ: адреса даны записью
                        account.addresses.clone()
                    } else {
                        account
                            .xpub
                            .as_deref()
                            .and_then(|x| derive_listed(x, coin, count, test))
                            .ok_or(tr!("неожиданный ответ Keywarden"))?
                    };
                    chains::find(
                        &*tor,
                        &chains::Query {
                            server: &server,
                            coin,
                            kind,
                            test,
                            xpub: account.xpub.as_deref(),
                            addresses: &addresses,
                        },
                        &progress,
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.epoch != epoch
                    || this.network(coin).map(|n| n.generation) != Some(generation)
                {
                    return;
                }
                if found.is_ok() {
                    this.updated = Some(chrono::Local::now().format("%H:%M").to_string());
                }
                // после нового обхода история могла измениться: при следующем открытии спросим
                if let Some(n) = this.network_mut(coin) {
                    n.history = None;
                    n.activity = None;
                    n.tokens = None;
                }
                if let Ok(f) = &found {
                    this.note_balance(coin, f.units);
                }
                if let Some(n) = this.network_mut(coin) {
                    n.balance = match found {
                        Ok(f) => Balance::Ready(f),
                        Err(e) => {
                            tracing::debug!("{}: {e}", coin.id());
                            Balance::Failed(e)
                        }
                    };
                }
                // вкладку с историей или связями открыли раньше, чем пришёл баланс: без этого
                // она так и ждала бы, пока её не откроют заново
                if this.coin == coin && this.has_history(coin) && matches!(this.section, 1 | 3 | 4)
                {
                    this.open_history(cx);
                }
                if this.coin == coin && Some(this.section) == Self::activity_tab(coin) {
                    this.open_activity(cx);
                }
                if this.coin == coin && Some(this.section) == Self::tokens_tab(coin) {
                    this.load_tokens(cx);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Адрес для получения в сети: выбранный человеком, иначе первый свободный, а пока
    /// обход адресов не прошёл, первый адрес счёта.
    pub(crate) fn receive(&self, n: &Network) -> Option<String> {
        if let Balance::Ready(f) = &n.balance {
            let at = |i: u32| {
                f.addresses
                    .iter()
                    .find(|a| a.chain == 0 && a.index == i)
                    .map(|a| a.address.clone())
            };
            let free = || f.receive().map(|a| a.address.clone());
            let picked = if chains::many_addresses(n.coin) {
                self.receive_at.and_then(at).or_else(free)
            } else {
                at(self.receive_at.unwrap_or(0))
            };
            if picked.is_some() {
                return picked;
            }
        }
        match &n.account {
            Some(Ok(a)) => Some(a.address.clone()),
            _ => None,
        }
    }

    /// «Новый адрес»: у сетей с обходом следующий свободный, у остальных ещё один счёт.
    pub(crate) fn next_address(&mut self, cx: &mut Context<Self>) {
        let coin = self.coin;
        let Some(id) = self.selected.clone() else {
            return;
        };
        if !chains::many_addresses(coin) {
            let mut count = 0;
            self.config.set_coin(&id, coin.id(), |p| {
                p.addresses = (p.addresses.max(1) + 1).min(20);
                count = p.addresses;
            });
            self.receive_at = Some(count - 1);
            self.request_account(coin, cx);
            return;
        }
        let Some(Network {
            balance: Balance::Ready(f),
            ..
        }) = self.network(coin)
        else {
            return;
        };
        let current = self
            .receive_at
            .or_else(|| f.receive().map(|a| a.index))
            .unwrap_or(0);
        // дальше обхода не уходим: адрес за его пределами кошелёк потом не найдёт
        let next = f
            .addresses
            .iter()
            .filter(|a| a.chain == 0 && !a.used)
            .map(|a| a.index)
            .find(|i| *i > current)
            .or_else(|| f.receive().map(|a| a.index));
        self.receive_at = next;
        self.copied = None;
        cx.notify();
    }

    pub(crate) fn set_script(&mut self, script: &str, cx: &mut Context<Self>) {
        let (coin, Some(id)) = (self.coin, self.selected.clone()) else {
            return;
        };
        self.config
            .set_coin(&id, coin.id(), |p| p.script = script.into());
        self.receive_at = None;
        self.request_account(coin, cx);
    }

    pub(crate) fn set_account(&mut self, by: i64, cx: &mut Context<Self>) {
        let (coin, Some(id)) = (self.coin, self.selected.clone()) else {
            return;
        };
        self.config.set_coin(&id, coin.id(), |p| {
            p.account = (i64::from(p.account) + by).clamp(0, 99) as u32
        });
        self.receive_at = None;
        self.request_account(coin, cx);
    }

    /// Открыть страницу сети.
    pub(crate) fn open_network(&mut self, coin: Coin, cx: &mut Context<Self>) {
        if self.network(coin).is_some() {
            self.page = Page::Wallet;
            self.section = 0;
            self.advanced = false;
            self.focus_network(coin, cx);
        }
    }

    /// Следующая вкладка страницы сети: у сетей с историей и связями их пять, у TRON тоже (ресурсы и история).
    pub(crate) fn step_section(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Page::Settings(form) = &mut self.page {
            form.next_tab();
            cx.notify();
            return;
        }
        if !matches!(self.page, Page::Wallet) {
            return;
        }
        let count = self.sections();
        self.set_section((self.section + 1) % count, window, cx);
    }

    pub(crate) fn set_section(
        &mut self,
        section: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.section = section;
        self.rows_shown = ROWS_STEP;
        // точки групп связей в таблице адресов берутся из истории
        if section == 1 && self.has_history(self.coin) {
            self.open_history(cx);
        }
        // в списке адресов у каждого видны и его токены
        if section == 1
            && Self::tokens_tab(self.coin).is_some()
            && self.network(self.coin).is_some_and(|n| n.tokens.is_none())
        {
            self.load_tokens(cx);
        }
        if Some(section) == Self::swap_tab(self.coin) {
            self.open_swap(window, cx);
        } else if section == Self::sign_tab(self.coin) {
            self.open_sign(window, cx);
        } else if Some(section) == Self::activity_tab(self.coin) {
            self.open_activity(cx);
        } else if Some(section) == Self::tokens_tab(self.coin) {
            self.token_error = None;
            self.open_tokens(window, cx);
        } else if section > 2 && self.coin == Coin::Tron {
            // форма при открытии спрашивает ресурсы сама; открытая спрашивает заново
            let fresh = self.acct.is_none();
            self.open_acct(window, cx);
            if !fresh {
                self.load_resources(cx);
            }
        } else if section == 3 && self.coin == Coin::Sol {
            self.open_acct(window, cx);
            self.load_sol_stake(cx);
        } else if section > 2 {
            self.open_history(cx);
        }
        if section == 2 {
            if matches!(self.coin, Coin::Eth | Coin::Bnb) {
                self.open_evm(window, cx);
            } else if matches!(self.coin, Coin::Sol | Coin::Tron) {
                self.open_acct(window, cx);
            } else {
                self.open_send(window, cx);
            }
        }
        cx.notify();
    }

    /// Перевести курсор на сеть: на главной это рамка карточки, на странице сети её смена.
    pub(crate) fn focus_network(&mut self, coin: Coin, cx: &mut Context<Self>) {
        if self.coin != coin {
            self.coin = coin;
            self.send = None;
            self.evm = None;
            self.acct = None;
            self.receive_at = None;
            self.copied = None;
            self.tab = 0;
            self.sign = None;
            self.swap = None;
            // вкладка осталась открытой, а сеть другая: её содержимое надо запросить заново
            self.section_stale = true;
        }
        cx.notify();
    }

    /// Открытая сеть только для наблюдения: в записи кошелька нет сид-фразы.
    pub(crate) fn watching(&self, coin: Coin) -> bool {
        matches!(
            self.network(coin).and_then(|n| n.account.as_ref()),
            Some(Ok(a)) if a.watch
        )
    }

    /// У открытого кошелька нет сид-фразы (наблюдение или отдельный ключ): часть сетей в
    /// записи может отсутствовать, и это не поломка.
    pub(crate) fn watch_wallet(&self) -> bool {
        self.networks
            .iter()
            .any(|n| matches!(&n.account, Some(Ok(a)) if a.watch || a.key))
    }

    /// Карточка вместо формы: подписать нечем.
    pub(crate) fn watch_panel(&self, title: &'static str, cx: &mut Context<Self>) -> Div {
        let theme = gpui_kit::component::ActiveTheme::theme(&**cx).clone();
        keywarden_kit::ui::panel(&theme)
            .child(keywarden_kit::ui::section(
                title,
                tr!("Этот кошелёк только для наблюдения: в записи нет сид-фразы, подписать нечем"),
                &theme,
            ))
            .child(
                div()
                    .px_4()
                    .py_3()
                    .border_t_1()
                    .border_color(theme.table_row_border)
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(tr!("Балансы, история и адреса доступны. Чтобы отправлять, импортируйте кошелёк по сид-фразе")),
            )
    }

    /// Сколько вкладок у страницы открытой сети.
    pub(crate) fn sections(&self) -> usize {
        Self::swap_tab(self.coin).unwrap_or(Self::sign_tab(self.coin)) + 1
    }

    pub(crate) fn step_network(&mut self, by: isize, cx: &mut Context<Self>) {
        // в открытом поиске стрелки двигают выбор в его списке
        if self.search_step(by, cx) || !matches!(self.page, Page::Wallet) {
            return;
        }
        // стрелки ходят в том же порядке, в каком карточки стоят на главной: с монетами впереди
        let mut order: Vec<&Network> = self.networks.iter().collect();
        order.sort_by_key(|n| !matches!(&n.balance, Balance::Ready(f) if f.units > 0));
        let n = order.len() as isize;
        let Some(at) = order.iter().position(|x| x.coin == self.coin) else {
            return;
        };
        let next = order[(at as isize + by).rem_euclid(n) as usize].coin;
        self.focus_network(next, cx);
    }

    pub(crate) fn step_wallet(&mut self, by: isize, cx: &mut Context<Self>) {
        let n = self.wallets.len() as isize;
        let at = self
            .wallets
            .iter()
            .position(|w| Some(w.id.as_str()) == self.selected.as_deref());
        if let Some(i) = at.filter(|_| n > 1) {
            let id = self.wallets[(i as isize + by).rem_euclid(n) as usize]
                .id
                .clone();
            self.select(id, cx);
        }
    }

    pub(crate) fn copy(&mut self, address: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(address.clone()));
        self.copied = Some(address);
        self.flash(tr!("Адрес скопирован"), cx);
    }

    /// Показать короткое сообщение внизу окна; через пару секунд оно гаснет само.
    pub(crate) fn flash(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        let id = self.toast.as_ref().map_or(0, |t| t.1) + 1;
        self.toast = Some((text.into(), id));
        self.tasks.push(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1800))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.toast.as_ref().is_some_and(|t| t.1 == id) {
                    this.toast = None;
                    // отметка у скопированного адреса живёт столько же, сколько сообщение
                    this.copied = None;
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    pub(crate) fn copy_receive(&mut self, cx: &mut Context<Self>) {
        if let Some(a) = self.network(self.coin).and_then(|n| self.receive(n)) {
            self.copy(a, cx);
        }
    }

    pub(crate) fn toggle_balances(&mut self, cx: &mut Context<Self>) {
        self.config.hide_balances = !self.config.hide_balances;
        self.config.save();
        cx.notify();
    }

    pub(crate) fn lock(&mut self, cx: &mut Context<Self>) {
        self.tasks
            .push(client::call(cx, Request::Lock, |_, _, _| {}));
    }

    /// Вернуться к кошельку из настроек, мастера или показа фразы.
    /// Открыть журнал страницей этого окна; повторное нажатие возвращает к кошельку.
    pub(crate) fn open_journal(&mut self, cx: &mut Context<Self>) {
        if matches!(self.page, Page::Journal) {
            self.page = Page::Wallet;
        } else {
            // журнал живёт, пока открыто окно: строки он копит и не на своей странице
            self.journal
                .get_or_insert_with(|| cx.new(crate::journal::JournalWindow::new));
            self.page = Page::Journal;
        }
        cx.notify();
    }

    pub(crate) fn back(&mut self, cx: &mut Context<Self>) {
        // Esc сначала закрывает поиск и окно выбора сервера
        if self.search.take().is_some() || self.server_pick.take().is_some() {
            return cx.notify();
        }
        self.page = Page::Wallet;
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::derive_listed;
    use keywarden_core::wallet_derive::Coin;

    #[test]
    fn listed_addresses_come_from_the_account_key() {
        // BIP84, фраза «abandon ... about»
        let xpub = "xpub6CatWdiZiodmUeTDp8LT5or8nmbKNcuyvz7WyksVFkKB4RHwCD3XyuvPEbvqAQY3rAPshWcMLoP2fMFMKHPJ4ZeZXYVUhLv1VMrjPC7PW6V";
        let started = std::time::Instant::now();
        let list = derive_listed(xpub, Coin::Eth, 3, false).unwrap();
        eprintln!("derive 3: {:?}", started.elapsed());
        assert_eq!(list.len(), 3);
        assert!(list.iter().all(|a| a.starts_with("0x") && a.len() == 42));
        assert_ne!(list[0], list[1]);
        assert!(derive_listed("не ключ", Coin::Eth, 1, false).is_none());
    }
}
