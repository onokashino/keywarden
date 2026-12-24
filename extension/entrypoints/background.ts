// Тонкая обёртка: вся логика (шифрование канала, классификация полей) в Rust/WASM
// (crates/keywarden-ext), решения о выдаче паролей принимает демон.
// WASM загружается только здесь, не в content script, и не выставляется сайтам.
import initWasm, { classifyData, classifyFields, generateKeypair, open, sameSite, seal } from '../wasm/keywarden_ext';
import type { ContentMsg, DataKind, FieldInfo, FieldRules, Login, Msg, OtpResult, PendingData, PendingSave, Reply, Status, Strength } from '../utils/messages';
import { loadPrefs, neverSave, savePrefs } from '../utils/prefs';
import { t } from '../utils/i18n';
import { cachedTheme, type Theme } from '../utils/theme';

const HOST = 'dev.keywarden.host';

type Keys = { clientId: string; public: string; secret: string; serverPublic?: string };

export default defineBackground(() => {
  const ready = initWasm({ module_or_path: browser.runtime.getURL('/keywarden_ext_bg.wasm') });

  // --- ключи расширения (храним локально, секрет не покидает расширение) ---
  async function keys(): Promise<Keys> {
    const { keywarden } = (await browser.storage.local.get('keywarden')) as { keywarden?: Keys };
    if (keywarden?.secret) return keywarden;
    await ready;
    const kp = JSON.parse(generateKeypair());
    const k: Keys = { clientId: crypto.randomUUID(), public: kp.public, secret: kp.secret };
    await browser.storage.local.set({ keywarden: k });
    return k;
  }

  // --- порты к keywarden-host: в каждом ответы приходят строго по порядку ---
  // Запрос, который ждёт ответа человека в окне Keywarden (до минуты), идёт своим портом:
  // иначе всё это время во всех вкладках молчали бы значок, меню под полями и popup
  type Lane = { port: Browser.runtime.Port | null; queue: { resolve: (v: any) => void; reject: (e: Error) => void }[] };
  const quick: Lane = { port: null, queue: [] };
  const asking: Lane = { port: null, queue: [] };
  // туда же долгие: оценка пароля ходит в Have I Been Pwned, QR-код 2FA спрашивает в окне
  const ASKS = new Set(['fill', 'totp', 'data_fill', 'reveal', 'passkey_create', 'passkey_get', 'strength', 'otp_from_image']);

  function connect(lane: Lane): Browser.runtime.Port {
    if (lane.port) return lane.port;
    const p = browser.runtime.connectNative(HOST);
    p.onMessage.addListener((m) => lane.queue.shift()?.resolve(m));
    p.onDisconnect.addListener(() => {
      const err = new Error(browser.runtime.lastError?.message ?? t('err_host_disconnected'));
      lane.queue.splice(0).forEach((q) => q.reject(err));
      lane.port = null;
    });
    lane.port = p;
    return p;
  }

  function send(message: unknown, lane: Lane = quick): Promise<any> {
    return new Promise((resolve, reject) => {
      lane.queue.push({ resolve, reject });
      try {
        connect(lane).postMessage(message);
      } catch (e) {
        lane.queue.pop();
        reject(e as Error);
      }
    });
  }

  class DaemonError extends Error {
    constructor(public code: string, message: string) {
      super(message);
    }
  }

  async function associate(): Promise<void> {
    const k = await keys();
    const r = await send({ type: 'associate', client_id: k.clientId, client_public: k.public, name: t('client_name', import.meta.env.BROWSER) }, asking);
    if (r.type !== 'associated') throw new DaemonError(r.code ?? 'error', r.message ?? t('err_connect_failed'));
    await browser.storage.local.set({ keywarden: { ...k, serverPublic: r.server_public } });
  }

  /// Зашифрованный запрос к демону.
  async function call(action: Record<string, unknown>): Promise<any> {
    await ready;
    const k = await keys();
    if (!k.serverPublic) throw new DaemonError('not_associated', t('err_not_associated'));
    const sealed = JSON.parse(seal(JSON.stringify(action), k.serverPublic, k.secret));
    if (sealed.error) throw new DaemonError('crypto', sealed.error);
    const lane = ASKS.has(String(action.action)) && action.quiet !== true ? asking : quick;
    const r = await send({ type: 'encrypted', client_id: k.clientId, nonce: sealed.nonce, message: sealed.message }, lane);
    if (r.type === 'error') throw new DaemonError(r.code, r.message);
    const opened = JSON.parse(open(r.nonce, r.message, k.serverPublic, k.secret));
    if (opened.error) throw new DaemonError('crypto', opened.error);
    const reply = JSON.parse(opened.plaintext);
    if (reply.result === 'error') throw new DaemonError(reply.code, reply.message);
    return reply;
  }

  async function status(): Promise<Status> {
    const k = await keys();
    try {
      if (!k.serverPublic) {
        await send({ type: 'probe' }).catch(() => {
          throw new Error(t('err_no_host'));
        });
        return { connected: true, associated: false, locked: false };
      }
      const r = await call({ action: 'status' });
      return { connected: true, associated: true, locked: r.locked };
    } catch (e) {
      const code = (e as DaemonError).code;
      if (code === 'locked') return { connected: true, associated: true, locked: true };
      if (code === 'not_associated') return { connected: true, associated: false, locked: false };
      // мост ответил, но служба молчит: чинится запуском приложения; иначе браузер не нашёл сам мост
      return { connected: false, associated: !!k.serverPublic, locked: false, error: (e as Error).message, reason: code === 'daemon' ? 'daemon' : 'host' };
    }
  }

  // popup и другие страницы самого расширения (их адрес chrome-extension:// или moz-extension://)
  // Окно расширения во фрейме страницы доверенное, только если его открыли мы сами по щелчку на значке:
  // popup.html доступен страницам, и сайт мог бы вставить его к себе невидимым и подставить под щелчки.
  const armed = new Map<number, string>();
  const panels = new Map<number, number>();
  const hydrated = browser.storage.session
    .get('panels')
    .then((s) => Object.entries((s.panels ?? {}) as Record<string, number>).forEach(([tab, frame]) => panels.set(+tab, frame)))
    .catch(() => {});
  const keepPanels = () => browser.storage.session.set({ panels: Object.fromEntries(panels) }).catch(() => {});
  browser.tabs.onRemoved.addListener((tabId) => {
    armed.delete(tabId);
    if (panels.delete(tabId)) keepPanels();
    // перехваченный пароль и прочее по вкладке не живут дольше самой вкладки
    pending.delete(tabId);
    for (const kind of ['card', 'identity']) {
      pendingData.delete(`${tabId}:${kind}`);
      lastData.delete(`${tabId}:${kind}`);
    }
    stepUser.delete(tabId);
    lastCheck.delete(tabId);
    lastFill.delete(tabId);
  });
  const fromExtension = (sender: Browser.runtime.MessageSender) =>
    !!sender.url?.startsWith(browser.runtime.getURL('/')) &&
    (!sender.tab || sender.frameId === 0 || (sender.tab.id !== undefined && panels.get(sender.tab.id) === sender.frameId));

  // --- вход в окне браузера (HTTP Basic), только с выданным в настройках разрешением ---
  const authTried = new Set<string>();
  async function basicAuth(d: { url: string; requestId: string; isProxy?: boolean; type?: string }) {
    // только сама страница: картинка или фрейм с чужого сайта могли бы выпросить пароль.
    // второй вопрос по тому же запросу значит, что учётка не подошла: дальше спрашивает браузер
    if (d.isProxy || d.type !== 'main_frame' || authTried.has(d.requestId)) return {};
    authTried.add(d.requestId);
    setTimeout(() => authTried.delete(d.requestId), 60_000);
    try {
      const logins = await withLastFirst(d.url, (await call({ action: 'get_logins', url: d.url })).logins as Login[]);
      // несколько учёток: выбирать молча нельзя, пусть спросит браузер
      if (logins.length !== 1) return {};
      const r = await call({ action: 'fill', id: logins[0].id, url: d.url, quiet: false });
      rememberUsed(d.url, logins[0].id);
      return { authCredentials: { username: r.username as string, password: r.password as string } };
    } catch {
      return {};
    }
  }
  // Chromium отдаёт ответ через callback, Firefox ждёт Promise
  const onAuth = (d: any, cb?: (r: unknown) => void) => {
    const p = basicAuth(d);
    if (!cb) return p;
    p.then(cb);
  };
  function watchAuth() {
    const ev = (browser as any).webRequest?.onAuthRequired;
    if (!ev || ev.hasListener(onAuth)) return;
    ev.addListener(onAuth, { urls: ['<all_urls>'] }, [import.meta.env.BROWSER === 'firefox' ? 'blocking' : 'asyncBlocking']);
  }
  watchAuth();
  browser.permissions.onAdded.addListener(watchAuth);

  /// куда отвечать: в тот фрейм страницы, откуда пришёл запрос; из окна расширения в саму вкладку
  const frameOf = (sender: Browser.runtime.MessageSender) => (fromExtension(sender) ? 0 : (sender.frameId ?? 0));

  // адрес берём у браузера (sender / вкладка), а не из сообщения страницы
  // `anyFrame`: заполнение по щелчку идёт и в чужой фрейм; тогда сайтом считается адрес самого фрейма
  async function pageUrl(sender: Browser.runtime.MessageSender, tabId?: number, anyFrame = false): Promise<string> {
    if (!fromExtension(sender) && sender.tab && sender.url) {
      // документ в песочнице (заголовок CSP sandbox, чужие загрузки на том же адресе) сайтом не считается
      const origin = (sender as { origin?: string }).origin;
      if (origin && origin !== new URL(sender.url).origin) throw new DaemonError('frame', t('err_frames'));
      // фрейм допускаем только с того же адреса, что сама вкладка (страница проверяет ещё и рамки между ними)
      if (!anyFrame && sender.frameId !== 0 && (!sender.tab.url || new URL(sender.url).origin !== new URL(sender.tab.url).origin)) throw new DaemonError('frame', t('err_frames'));
      return sender.url;
    }
    const tab = tabId !== undefined ? await browser.tabs.get(tabId) : (await browser.tabs.query({ active: true, currentWindow: true }))[0];
    if (!tab?.url) throw new DaemonError('no_tab', t('err_no_tab'));
    return tab.url;
  }

  /// вкладка за время ожидания не ушла на другой сайт: секрет одного сайта не попадёт в форму другого
  async function stillAt(tabId: number, url: string) {
    const now = (await browser.tabs.get(tabId)).url;
    if (!now || new URL(now).origin !== new URL(url).origin) throw new DaemonError('no_tab', t('err_no_tab'));
  }

  function tabOf(sender: Browser.runtime.MessageSender, tabId?: number): Promise<number> {
    if (fromExtension(sender) && tabId !== undefined) return Promise.resolve(tabId);
    if (!fromExtension(sender) && sender.tab?.id !== undefined) return Promise.resolve(sender.tab.id);
    return browser.tabs.query({ active: true, currentWindow: true }).then((t) => t[0].id!);
  }

  // последнее заполнение логина во вкладке: на следующем шаге входа того же сайта вставим код 2FA
  const lastFill = new Map<number, { site: string; id: string; at: number }>();
  const hostOf = (url: string) => new URL(url).hostname;

  // последний аккаунт, которым входили на сайт: в меню и popup он первый (хранится только здесь)
  async function rememberUsed(url: string, id: string) {
    const { lastUsed = {} } = (await browser.storage.local.get('lastUsed')) as { lastUsed?: Record<string, string> };
    await browser.storage.local.set({ lastUsed: { ...lastUsed, [hostOf(url)]: id } });
  }
  async function withLastFirst(url: string, logins: Login[]): Promise<Login[]> {
    const { lastUsed = {} } = (await browser.storage.local.get('lastUsed')) as { lastUsed?: Record<string, string> };
    const last = lastUsed[hostOf(url)];
    return [...logins].sort((a, b) => Number(b.id === last) - Number(a.id === last));
  }

  // число аккаунтов сайта на значке расширения (как у Bitwarden); без связи и в блокировке пусто
  async function badge(tabId: number, url?: string) {
    let text = '';
    if (url?.startsWith('http')) {
      try {
        const n = ((await call({ action: 'get_logins', url })).logins as Login[]).length;
        text = n ? String(n) : '';
      } catch {
        text = '';
      }
    }
    await browser.action.setBadgeText({ tabId, text }).catch(() => {});
  }
  browser.action.setBadgeBackgroundColor({ color: '#7c5cff' }).catch(() => {});
  /// база изменилась или закрылась: счётчик на значке и списки под полями берутся заново
  async function changed() {
    const { rev = 0 } = (await browser.storage.local.get('rev')) as { rev?: number };
    await browser.storage.local.set({ rev: rev + 1 });
    await browser.storage.session.remove('popup').catch(() => {});
    const [tab] = await browser.tabs.query({ active: true, currentWindow: true });
    if (tab?.id !== undefined) badge(tab.id, tab.url);
  }

  // тема приложения: спрашиваем у демона и кладём в хранилище, откуда её берут popup и страницы
  async function theme(): Promise<Theme | null> {
    const r = await send({ type: 'theme' }).catch(() => null);
    // демон не ответил: остаётся то, что запомнили в прошлый раз
    if (!r) return cachedTheme();
    const next: Theme | null = r.type === 'theme' && Object.keys(r.colors ?? {}).length ? { mode: r.mode, colors: r.colors } : null;
    if (JSON.stringify(next) !== JSON.stringify(await cachedTheme())) await browser.storage.local.set({ theme: next });
    const accent = next?.colors['primary.background']?.slice(0, 7) ?? '#7c5cff';
    browser.action.setBadgeBackgroundColor({ color: accent }).catch(() => {});
    return next;
  }
  theme();
  browser.tabs.onActivated.addListener(({ tabId }) => browser.tabs.get(tabId).then((t) => badge(tabId, t.url)).catch(() => {}));
  browser.tabs.onUpdated.addListener((tabId, info, t) => {
    if (info.status === 'complete') badge(tabId, t.url);
  });

  // предложение сохранить пароль переживает переход на следующую страницу
  const pending = new Map<number, PendingSave & { url: string; at: number; check?: Promise<Strength | null> }>();
  // то же для карты и личных данных после оплаты: номер карты живёт здесь не дольше 5 минут
  // ключ: вкладка и тип; в одной форме оплаты бывают и карта, и адрес
  const pendingData = new Map<string, { url: string; site: string; kind: DataKind; fields: Record<string, string>; state: 'new' | 'changed'; id?: string; at: number }>();
  const lastData = new Map<string, number>();

  // оценку считает демон: пароль уходит только ему, тем же каналом, что и для сохранения
  const strengthOf = (password: string, hints: string[]): Promise<Strength | null> =>
    call({ action: 'strength', password, hints: hints.filter(Boolean) }).then(
      (r) => ({ score: r.score, reused: r.reused, breached: r.breached ?? null }),
      () => null,
    );

  /// требования поля со страницы: только строки и разумные числа
  function fieldRules(r: unknown): FieldRules | null {
    if (!r || typeof r !== 'object') return null;
    const x = r as Record<string, unknown>;
    const text = (v: unknown) => (typeof v === 'string' ? v.slice(0, 1000) : '');
    const num = (v: unknown) => (Number.isInteger(v) && (v as number) > 0 && (v as number) <= 1000 ? (v as number) : null);
    return { passwordrules: text(x.passwordrules), minlength: num(x.minlength), maxlength: num(x.maxlength), pattern: text(x.pattern) };
  }

  /// поля карты или анкеты со страницы: только известные роли и строки
  const DATA_ROLES = ['cc-name', 'cc-number', 'cc-exp', 'cc-exp-month', 'cc-exp-year', 'cc-csc', 'name', 'given-name', 'additional-name', 'family-name', 'email', 'tel', 'organization', 'street-address', 'address-line1', 'address-level2', 'postal-code', 'country', 'country-name'];
  function dataFields(f: unknown): Record<string, string> {
    const out: Record<string, string> = {};
    if (!f || typeof f !== 'object') return out;
    for (const [k, v] of Object.entries(f)) if (DATA_ROLES.includes(k) && typeof v === 'string' && v.trim()) out[k] = v.trim().slice(0, 200);
    return out;
  }

  /// что показать в окне «сохранить карту»: хвост номера и срок, без самого номера и кода
  function describeData(p: { site: string; kind: DataKind; fields: Record<string, string>; state: 'new' | 'changed' }): PendingData {
    const f = p.fields;
    if (p.kind === 'card') {
      const exp = f['cc-exp'] || [f['cc-exp-month'], f['cc-exp-year']?.slice(-2)].filter(Boolean).join('/');
      return { site: p.site, kind: p.kind, state: p.state, title: `•• ${(f['cc-number'] ?? '').replace(/\D/g, '').slice(-4)}`, sub: [f['cc-name'], exp].filter(Boolean).join(' · ') };
    }
    const name = [f['given-name'], f['family-name']].filter(Boolean).join(' ') || f['name'] || f['email'] || p.site;
    return { site: p.site, kind: p.kind, state: p.state, title: name, sub: [f['email'], f['street-address'] ?? f['address-line1'], f['address-level2']].filter((x) => x && x !== name).join(' · ') };
  }
  // логин с первой страницы входа в два шага, ждёт пароль со второй
  const stepUser = new Map<number, { site: string; username: string; at: number }>();
  // когда вкладка последний раз спрашивала «сохранить пароль?»
  const lastCheck = new Map<number, number>();

  let wasLocked = false;
  /// Заполнение из окна расширения: отвечает тот фрейм сайта, где нашлась форма входа.
  async function intoPage(tabId: number, m: ContentMsg) {
    // панель на странице знает свою вкладку, но форма может быть во фрейме того же сайта: спрашиваем все,
    // чужие фреймы на это сообщение молчат
    const ok = await browser.tabs.sendMessage(tabId, m).catch(() => false);
    if (!ok) throw new DaemonError('no_form', t(m.type === 'fillOtp' ? 'toast_no_otp_field' : 'toast_no_login_field'));
  }

  async function handle(msg: Msg, sender: Browser.runtime.MessageSender): Promise<unknown> {
    await hydrated;
    switch (msg.type) {
      case 'panelAuth': {
        const tab = sender.tab?.id;
        if (tab === undefined || sender.frameId === undefined || !sender.url?.startsWith(browser.runtime.getURL('/')) || armed.get(tab) !== msg.token) return false;
        armed.delete(tab);
        panels.set(tab, sender.frameId);
        await keepPanels();
        return true;
      }
      case 'status': {
        const st = await status();
        // база закрылась не из расширения: запомненный список окна больше показывать нельзя
        if (!st.connected || !st.associated || st.locked) browser.storage.session.remove('popup').catch(() => {});
        else if (wasLocked) changed();
        wasLocked = st.connected && st.locked;
        return st;
      }
      case 'associate':
        return associate();
      case 'classify': {
        await ready;
        const json = JSON.stringify(msg.fields as FieldInfo[]);
        return { forms: JSON.parse(classifyFields(json)), data: JSON.parse(classifyData(json)) };
      }
      case 'logins': {
        const url = await pageUrl(sender, msg.tabId, true);
        const r = await call({ action: 'get_logins', url });
        return withLastFirst(url, r.logins as Login[]);
      }
      case 'fill': {
        // вкладка выбирается один раз: пока висит вопрос в Keywarden, активной могла стать другая
        const tabId = await tabOf(sender, msg.tabId);
        const url = await pageUrl(sender, tabId, true);
        // подписи соседних полей формы: демон вернёт свои поля записи с такими именами
        const extra = Array.isArray(msg.extra) ? msg.extra.filter((x) => typeof x === 'string').slice(0, 40).map((x) => x.slice(0, 80)) : [];
        const r = await call({ action: 'fill', id: msg.id, url, quiet: !!msg.quiet && !fromExtension(sender), extra });
        lastFill.set(tabId, { site: hostOf(url), id: msg.id, at: Date.now() });
        rememberUsed(url, msg.id);
        if (fromExtension(sender)) {
          // из popup: передаём учётку content script вкладки
          await stillAt(tabId, url);
          await intoPage(tabId, { type: 'fillWith', username: r.username, password: r.password });
          return null;
        }
        return { username: r.username, password: r.password, extra: r.extra ?? [] };
      }
      // карты и личные данные: список без значений, сами значения только вкладке после согласия в Keywarden
      case 'dataList':
        return (await call({ action: 'data_list', kind: msg.kind })).logins as Login[];
      case 'dataFill': {
        if (fromExtension(sender)) throw new DaemonError('denied', t('err_page_only'));
        return (await call({ action: 'data_fill', id: msg.id, url: await pageUrl(sender, undefined, true) })).fields as Record<string, string>;
      }
      case 'copyOtp': {
        // только вкладка, которая минуту назад заполнила именно эту запись
        if (fromExtension(sender) || !(await loadPrefs()).otpClipboard) return false;
        const f = lastFill.get(await tabOf(sender));
        if (!f || f.id !== msg.id || Date.now() - f.at > 60_000 || hostOf(await pageUrl(sender)) !== f.site) return false;
        await call({ action: 'copy', id: msg.id, field: 'totp' });
        return true;
      }
      case 'totp': {
        const tabId = await tabOf(sender, msg.tabId);
        const url = await pageUrl(sender, tabId, true);
        const r = await call({ action: 'totp', id: msg.id, url });
        if (fromExtension(sender)) {
          await stillAt(tabId, url);
          await intoPage(tabId, { type: 'fillOtp', code: r.code });
          return null;
        }
        return r.code as string;
      }
      case 'generate': {
        // поле нового пароля на сайте: те же настройки, что выбраны в генераторе popup, с поправкой
        // на требования поля (passwordrules, minlength, maxlength, pattern)
        const { genOptions } = await browser.storage.local.get('genOptions');
        return (await call({ action: 'generate', options: genOptions ?? null, rules: fieldRules(msg.rules) })).password as string;
      }
      case 'generateWith': {
        if (!fromExtension(sender)) throw new DaemonError('denied', t('err_extension_only'));
        await browser.storage.local.set({ genOptions: msg.options });
        const r = await call({ action: 'generate', options: msg.options });
        return { password: r.password as string, entropy: r.entropy as number };
      }
      case 'fillNew':
        if (!fromExtension(sender)) throw new DaemonError('denied', t('err_extension_only'));
        await browser.tabs.sendMessage(await tabOf(sender, msg.tabId), { type: 'fillNew', password: msg.password }, { frameId: frameOf(sender) });
        return null;
      // поиск по базе, карточка и копирование: только из popup, не со страниц сайтов
      case 'search':
        if (!fromExtension(sender)) throw new DaemonError('denied', t('err_extension_only'));
        return (await call({ action: 'search', query: msg.query, filter: msg.filter ?? null })).logins as Login[];
      case 'delete':
        if (!fromExtension(sender)) throw new DaemonError('denied', t('err_extension_only'));
        await call({ action: 'delete', id: msg.id });
        changed();
        return null;
      case 'lock':
        if (!fromExtension(sender)) throw new DaemonError('denied', t('err_extension_only'));
        await call({ action: 'lock' });
        changed();
        return null;
      case 'edit': {
        // запись из окна расширения: всё в ней ввёл сам пользователь
        if (!fromExtension(sender)) throw new DaemonError('denied', t('err_extension_only'));
        const r = await call({ action: 'edit', ...msg.edit });
        changed();
        return r.id as string;
      }
      case 'templates':
        if (!fromExtension(sender)) throw new DaemonError('denied', t('err_extension_only'));
        return (await call({ action: 'templates' })).kinds;
      case 'reveal':
        if (!fromExtension(sender)) throw new DaemonError('denied', t('err_extension_only'));
        return (await call({ action: 'reveal', id: msg.id, field: msg.field })).value as string;
      case 'copyText':
        if (!fromExtension(sender)) throw new DaemonError('denied', t('err_extension_only'));
        await call({ action: 'copy_text', text: msg.text });
        return true;
      case 'facets': {
        if (!fromExtension(sender)) throw new DaemonError('denied', t('err_extension_only'));
        const r = await call({ action: 'facets' });
        return { folders: r.folders, tags: r.tags };
      }
      case 'item':
        if (!fromExtension(sender)) throw new DaemonError('denied', t('err_extension_only'));
        return (await call({ action: 'item', id: msg.id })).item;
      case 'copy':
        if (!fromExtension(sender)) throw new DaemonError('denied', t('err_extension_only'));
        await call({ action: 'copy', id: msg.id, field: msg.field });
        return true;
      case 'autoOtp': {
        // только content script самой вкладки, только тот же сайт, только 3 минуты и один раз
        if (fromExtension(sender) || !(await loadPrefs()).autoOtp) return null;
        const tab = await tabOf(sender);
        const f = lastFill.get(tab);
        const url = await pageUrl(sender);
        if (!f || Date.now() - f.at > 3 * 60_000 || hostOf(url) !== f.site) return null;
        const logins = (await call({ action: 'get_logins', url })).logins as Login[];
        if (!logins.some((l) => l.id === f.id && l.has_otp)) return null;
        lastFill.delete(tab);
        return (await call({ action: 'totp', id: f.id, url })).code as string;
      }
      case 'neverSave': {
        const tab = await tabOf(sender, msg.tabId);
        const p = pending.get(tab);
        pending.delete(tab);
        if (!p) return null;
        const prefs = await loadPrefs();
        // с портом, если он не обычный: «никогда» для localhost:3000 не глушит соседнюю службу
        const site = new URL(p.url).host;
        if (!prefs.neverSites.includes(site)) await savePrefs({ ...prefs, neverSites: [...prefs.neverSites, site] });
        return true;
      }
      case 'submitted': {
        const url = await pageUrl(sender);
        const from = await tabOf(sender);
        // не стираем после первого раза: одну отправку формы страница сообщает дважды (Enter и submit)
        const step = stepUser.get(from);
        if (!msg.password) {
          if (msg.username) stepUser.set(from, { site: hostOf(url), username: msg.username, at: Date.now() });
          return null;
        }
        // пароль пришёл со второй страницы входа: логин берём с первой (та же вкладка и сайт, не старше 5 минут)
        if (!msg.username && step && step.site === hostOf(url) && Date.now() - step.at < 5 * 60_000) msg.username = step.username;
        // не чаще раза в 2 секунды на вкладку: одна отправка приходит дважды (Enter и submit),
        // а частые проверки разных паролей это перебор со стороны страницы
        const last = lastCheck.get(from);
        lastCheck.set(from, Date.now());
        if (last !== undefined && Date.now() - last < 2000) return null;
        const prefs = await loadPrefs();
        if (!prefs.offerSave || neverSave(prefs, url)) return null;
        // в форме смены пароля поля логина обычно нет: это учётка, которой здесь входили последней
        if (!msg.username) {
          const logins = await call({ action: 'get_logins', url })
            .then(async (r) => withLastFirst(url, r.logins as Login[]))
            .catch(() => [] as Login[]);
          if (logins.length > 0) msg.username = logins[0].username;
        }
        // база заблокирована: предложение не теряем, страница покажет «Разблокировать»
        const r = await call({ action: 'check_save', url, username: msg.username, password: msg.password }).catch((e) => {
          if ((e as DaemonError).code !== 'locked') throw e;
          return { state: 'locked' as const, id: undefined };
        });
        if (r.state === 'same') return null;
        const site = new URL(url).hostname;
        const check = r.state === 'locked' ? undefined : strengthOf(msg.password, [msg.username, site]);
        const offer = { site, url, username: msg.username, password: msg.password, state: r.state, id: r.id, at: Date.now(), check };
        pending.set(from, offer);
        // пароль в памяти не дольше, чем живёт предложение (5 минут), даже если вкладку не закрыли
        setTimeout(() => {
          if (pending.get(from) === offer) pending.delete(from);
        }, 5 * 60_000);
        // форма была во фрейме: окно сохранения показывает сама вкладка
        if (frameOf(sender) !== 0) browser.tabs.sendMessage(from, { type: 'showSave' }, { frameId: 0 }).catch(() => {});
        return true;
      }
      case 'pendingSave': {
        const tab = await tabOf(sender, msg.tabId);
        const p = pending.get(tab);
        // предложение живёт 5 минут и только на том же сайте; после регистрации сайт часто уводит на соседний поддомен
        if (!p || Date.now() - p.at > 5 * 60_000) return null;
        await ready;
        if (!sameSite(new URL(await pageUrl(sender, msg.tabId)).hostname, p.site)) return null;
        if (p.state === 'locked') {
          // после разблокировки узнаём, новая это учётка или уже сохранённая
          const r = await call({ action: 'check_save', url: p.url, username: p.username, password: p.password }).catch(() => null);
          if (r?.state === 'same') {
            pending.delete(tab);
            return null;
          }
          if (r) Object.assign(p, { state: r.state, id: r.id, check: strengthOf(p.password, [p.username, p.site]) });
          else return { site: p.site, username: p.username, password: '', state: 'locked' };
        }
        // проверка утечек может задержаться: окно без оценки лучше, чем окно через полминуты
        const strength = await Promise.race([p.check ?? null, new Promise<null>((r) => setTimeout(() => r(null), 3000))]);
        // пароль отдаём только той же вкладке того же сайта, где его только что ввели: показать по глазу
        return { site: p.site, username: p.username, password: p.password, state: p.state, strength };
      }
      case 'submittedData': {
        // только страница сама, без чужих фреймов: окно сохранения рисует она
        if (fromExtension(sender)) return null;
        const url = await pageUrl(sender);
        const from = await tabOf(sender);
        const kind: DataKind | null = msg.kind === 'card' || msg.kind === 'identity' ? msg.kind : null;
        const prefs = await loadPrefs();
        if (!kind || !prefs.offerSaveData || neverSave(prefs, url)) return null;
        // как с паролями: одна отправка приходит дважды, частые проверки похожи на перебор
        const key = `${from}:${kind}`;
        const last = lastData.get(key);
        lastData.set(key, Date.now());
        if (last !== undefined && Date.now() - last < 2000) return null;
        const fields = dataFields(msg.fields);
        // база закрыта или это не карта и не анкета: молчим
        const r = await call({ action: 'check_data', url, kind, fields }).catch(() => null);
        if (!r || r.state === 'same') return null;
        const offer = { url, site: new URL(url).hostname, kind, fields, state: r.state as 'new' | 'changed', id: r.id ?? undefined, at: Date.now() };
        pendingData.set(key, offer);
        setTimeout(() => {
          if (pendingData.get(key) === offer) pendingData.delete(key);
        }, 5 * 60_000);
        if (frameOf(sender) !== 0) browser.tabs.sendMessage(from, { type: 'showSave' }, { frameId: 0 }).catch(() => {});
        return true;
      }
      case 'pendingData': {
        if (fromExtension(sender)) return null;
        const tab = await tabOf(sender);
        const host = new URL(await pageUrl(sender)).hostname;
        await ready;
        // сначала карта, потом адрес: окно на странице одно
        for (const kind of ['card', 'identity']) {
          const p = pendingData.get(`${tab}:${kind}`);
          if (p && Date.now() - p.at < 5 * 60_000 && sameSite(host, p.site)) return describeData(p);
        }
        return null;
      }
      case 'saveData': {
        if (fromExtension(sender)) return null;
        const key = `${await tabOf(sender)}:${msg.kind}`;
        const p = pendingData.get(key);
        pendingData.delete(key);
        if (!p || !msg.accept) return null;
        await call({ action: 'save_data', url: p.url, kind: p.kind, fields: p.fields, update_id: p.state === 'changed' ? p.id : null });
        changed();
        return true;
      }
      case 'otpFromPage': {
        // только из окна расширения: снимок вкладки по просьбе человека, не страницы
        if (!fromExtension(sender)) throw new DaemonError('denied', t('err_extension_only'));
        const tabId = await tabOf(sender, msg.tabId);
        const tab = await browser.tabs.get(tabId);
        // снимок берётся с видимой вкладки окна: это должна быть та, чей сайт получит код
        if (!tab.active || !tab.url?.startsWith('http')) throw new DaemonError('no_tab', t('err_no_tab'));
        // панель Keywarden на странице закрыла бы часть снимка: на мгновение прячем её
        const panel = sender.tab?.id === tabId;
        if (panel) await browser.tabs.sendMessage(tabId, { type: 'panelHide', hidden: true }, { frameId: 0 }).catch(() => {});
        let shot: string;
        try {
          await new Promise((r) => setTimeout(r, 150));
          // JPEG: снимок экрана с высокой плотностью в PNG не влезает в сообщение к keywarden-host
          shot = await browser.tabs.captureVisibleTab(tab.windowId, { format: 'jpeg', quality: 92 });
        } finally {
          if (panel) browser.tabs.sendMessage(tabId, { type: 'panelHide', hidden: false }, { frameId: 0 }).catch(() => {});
        }
        // за время снимка вкладку переключили или увели на другой адрес: код чужой страницы не берём
        const after = await browser.tabs.get(tabId);
        if (!after.active || after.url !== tab.url) throw new DaemonError('no_tab', t('err_no_tab'));
        const r = await call({ action: 'otp_from_image', url: tab.url, image: shot.slice(shot.indexOf(',') + 1), id: msg.id ?? null });
        if (r.result === 'otp_added') {
          changed();
          return { added: true, title: r.title, label: r.label } satisfies OtpResult;
        }
        return { added: false, label: r.label, candidates: r.candidates } satisfies OtpResult;
      }
      case 'save': {
        const tab = await tabOf(sender, msg.tabId);
        const p = pending.get(tab);
        pending.delete(tab);
        if (!p || !msg.accept || p.state === 'locked') return null;
        // логин можно поправить в окне, но только у новой записи: обновление идёт по id найденной
        const username = p.state === 'new' && typeof msg.username === 'string' ? msg.username.trim() : p.username;
        await call({ action: 'save', url: p.url, username, password: p.password, update_id: p.state === 'changed' ? p.id : null });
        changed();
        return true;
      }
      case 'passkeyCreate':
        return (await call({ action: 'passkey_create', url: await pageUrl(sender), options: msg.options })).credential;
      case 'passkeyList':
        return (await call({ action: 'passkey_list', url: await pageUrl(sender), options: msg.options })).candidates as Login[];
      case 'passkeyGet':
        return (await call({ action: 'passkey_get', url: await pageUrl(sender), options: msg.options, id: msg.id })).credential;
      case 'theme':
        return theme();
      case 'openUnlock':
        await send({ type: 'open_unlock' });
        return null;
      default:
        // popup новее фоновой части: Chrome ещё держит старый service worker
        throw new DaemonError('outdated', t('err_outdated'));
    }
  }

  browser.runtime.onMessage.addListener((msg: Msg, sender) => {
    return handle(msg, sender).then(
      (value): Reply<unknown> => ({ ok: true, value }),
      (e): Reply<unknown> => ({ ok: false, code: (e as DaemonError).code ?? 'error', error: (e as Error).message }),
    );
  });

  // значок K: панель на странице; где расширениям нельзя (chrome://, магазин), обычное окно Chrome
  if (import.meta.env.BROWSER !== 'firefox') {
    browser.action.setPopup({ popup: '' }).catch(() => {});
    browser.action.onClicked.addListener(async (tab) => {
      const toggle = () => {
        const token = crypto.randomUUID();
        armed.set(tab.id!, token);
        return browser.tabs.sendMessage(tab.id!, { type: 'togglePanel', token }, { frameId: 0 });
      };
      try {
        if (tab.id === undefined || !tab.url?.startsWith('http')) throw new Error('служебная страница');
        try {
          await toggle();
        } catch {
          // вкладка открыта до обновления расширения: скрипта страницы на ней нет, подгружаем по клику
          await browser.scripting.executeScript({ target: { tabId: tab.id }, files: ['/content-scripts/content.js'] });
          await toggle();
        }
      } catch {
        await browser.action.setPopup({ popup: 'popup.html' });
        await (browser.action as any).openPopup?.().catch(() => {});
        await browser.action.setPopup({ popup: '' });
      }
    });
  }

  // --- меню по правой кнопке мыши ---
  const MENU: [string, Parameters<typeof t>[0] | null][] = [
    ['kw-fill', 'ctx_fill'],
    ['kw-copy-username', 'ctx_copy_username'],
    ['kw-copy-password', 'ctx_copy_password'],
    ['kw-copy-totp', 'ctx_copy_totp'],
    ['kw-sep-1', null],
    ['kw-card', 'ctx_card'],
    ['kw-identity', 'ctx_identity'],
    ['kw-sep-2', null],
    ['kw-generate', 'ctx_generate'],
  ];
  // service worker просыпается много раз: без removeAll пункты создавались бы повторно с ошибкой
  browser.contextMenus.removeAll().then(() => {
    const documentUrlPatterns = ['http://*/*', 'https://*/*'];
    browser.contextMenus.create({ id: 'kw', title: 'Keywarden', contexts: ['page', 'editable'], documentUrlPatterns });
    for (const [id, key] of MENU) {
      browser.contextMenus.create(
        key
          ? { id, parentId: 'kw', title: t(key), contexts: ['page', 'editable'], documentUrlPatterns }
          : { id, parentId: 'kw', type: 'separator', contexts: ['page', 'editable'], documentUrlPatterns },
      );
    }
  });
  browser.contextMenus.onClicked.addListener(async (info, tab) => {
    const tabId = tab?.id;
    const url = tab?.url;
    if (tabId === undefined || !url) return;
    const tell = (m: ContentMsg) => browser.tabs.sendMessage(tabId, m, { frameId: 0 }).catch(() => null);
    if (info.frameId) {
      // во фрейме по правой кнопке только вход и карта: остальное там выключено
      const action = info.menuItemId === 'kw-card' ? 'card' : info.menuItemId === 'kw-fill' ? 'fill' : null;
      if (!action) return void tell({ type: 'notify', text: t('err_frames') });
      return void browser.tabs.sendMessage(tabId, { type: 'ctx', action }, { frameId: info.frameId }).catch(() => null);
    }
    try {
      const id = String(info.menuItemId);
      if (id === 'kw-fill') return void tell({ type: 'ctx', action: 'fill' });
      if (id === 'kw-card') return void tell({ type: 'ctx', action: 'card' });
      if (id === 'kw-identity') return void tell({ type: 'ctx', action: 'identity' });
      if (id === 'kw-generate') {
        const { genOptions } = await browser.storage.local.get('genOptions');
        const password = (await call({ action: 'generate', options: genOptions ?? null })).password as string;
        return void tell({ type: 'ctx', action: 'generate', password });
      }
      const field = id.replace('kw-copy-', '') as 'username' | 'password' | 'totp';
      if (!['username', 'password', 'totp'].includes(field)) return;
      let logins = await withLastFirst(url, (await call({ action: 'get_logins', url })).logins as Login[]);
      if (field === 'totp') logins = logins.filter((l) => l.has_otp);
      if (!logins.length) return void tell({ type: 'notify', text: t(field === 'totp' ? 'menu_no_otp' : 'menu_no_logins') });
      let pick: string | null = logins[0].id;
      if (logins.length > 1) pick = (await tell({ type: 'choose', logins, title: t(MENU.find((m) => m[0] === id)![1]!) })) as string | null;
      // ответ вкладки проверяем: скопировать можно только учётку этого сайта
      if (!pick || !logins.some((l) => l.id === pick)) return;
      await call({ action: 'copy', id: pick, field });
      tell({ type: 'notify', text: t('toast_copied') });
    } catch (e) {
      if ((e as DaemonError).code === 'locked') {
        tell({ type: 'notify', text: t('toast_vault_locked_open') });
        send({ type: 'open_unlock' }).catch(() => {});
      } else tell({ type: 'notify', text: (e as Error).message });
    }
  });

  browser.commands.onCommand.addListener(async (command) => {
    if (command !== 'fill-login') return;
    const [tab] = await browser.tabs.query({ active: true, currentWindow: true });
    if (tab?.id !== undefined) browser.tabs.sendMessage(tab.id, { type: 'triggerFill' }, { frameId: 0 }).catch(() => {});
  });
});
