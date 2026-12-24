// Настройки расширения: каждую новую функцию можно выключить. Хранятся в storage.local браузера.

export type Prefs = {
  /// значок Keywarden в полях логина и пароля
  icons: boolean;
  /// меню аккаунтов под полем при фокусе (иначе только по значку K)
  menuOnFocus: boolean;
  /// после входа предлагать сохранить или обновить пароль
  offerSave: boolean;
  /// после оплаты предлагать сохранить карту, после анкеты личные данные
  offerSaveData: boolean;
  /// после заполнения логина Keywarden сам вставит код 2FA на следующем шаге того же сайта
  autoOtp: boolean;
  /// после автоматической вставки кода 2FA сразу отправить форму
  otpSubmit: boolean;
  /// после заполнения логина и пароля код 2FA этой записи кладётся в буфер обмена
  otpClipboard: boolean;
  /// заполнять логин и пароль сразу при открытии страницы (только уже разрешённые сайты с одной записью)
  fillOnLoad: boolean;
  /// сайты, где сохранять пароль не предлагаем никогда: `example.com` или с портом `localhost:3000`
  neverSites: string[];
  /// сайты, где расширение ничего не показывает само: ни значков, ни меню, ни предложений сохранить
  offSites: string[];
};

export const DEFAULT_PREFS: Prefs = { icons: true, menuOnFocus: true, offerSave: true, offerSaveData: true, autoOtp: true, otpSubmit: false, otpClipboard: true, fillOnLoad: false, neverSites: [], offSites: [] };

export async function loadPrefs(): Promise<Prefs> {
  const { prefs } = await browser.storage.local.get('prefs');
  return { ...DEFAULT_PREFS, ...(prefs ?? {}) };
}

export async function savePrefs(p: Prefs): Promise<void> {
  await browser.storage.local.set({ prefs: p });
}

/// Разрешения для входа в окне браузера (HTTP Basic): выдаются переключателем в настройках.
export const AUTH_PERMS = {
  permissions: import.meta.env.BROWSER === 'firefox' ? ['webRequest', 'webRequestBlocking'] : ['webRequest', 'webRequestAuthProvider'],
  origins: ['<all_urls>'],
} as any;

/// Запись списка «никогда не предлагать» из того, что ввели руками: адрес, хост или хост с портом.
export function siteKey(text: string): string | null {
  const x = text.trim();
  try {
    const u = new URL(/^[a-z][a-z0-9+.-]*:\/\//i.test(x) ? x : `http://${x}`);
    return u.hostname ? u.host.toLowerCase() : null;
  } catch {
    return null;
  }
}

/// Сайт в списке целиком (любой порт) или именно с этим портом.
export function listed(sites: string[], url: string): boolean {
  const u = new URL(url);
  return sites.includes(u.hostname) || sites.includes(u.host);
}
export const neverSave = (p: Prefs, url: string) => listed(p.neverSites, url) || listed(p.offSites, url);
