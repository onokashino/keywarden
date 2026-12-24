// Сообщения между content script / popup и background. Логика в Rust (WASM) и в демоне.

export type FieldInfo = {
  index: number;
  form: number;
  type: string;
  name: string;
  id: string;
  autocomplete: string;
  placeholder: string;
  label: string;
  visible: boolean;
  maxlength: number | null;
};

export type LoginForm = {
  form: number;
  username: number | null;
  password: number | null;
  new_passwords: number[];
  otp: number | null;
};

/// поле карты или личных данных: role как токен autocomplete (cc-number, given-name…)
export type DataField = { index: number; form: number; group: 'card' | 'identity'; role: string; auto: boolean };
export type Classified = { forms: LoginForm[]; data: DataField[] };

export type Login = { id: string; title: string; username: string; group: string; has_otp: boolean; url?: string; kind?: string };

export type Folder = { id: string; name: string; depth: number; count: number };
export type Filter = { group?: string; kind?: string; tag?: string };

export type Item = {
  id: string;
  title: string;
  username: string;
  url: string;
  group: string;
  has_password: boolean;
  /// [код, осталось секунд, период]
  totp: [string, number, number] | null;
  kind?: string;
  /// публичные адреса кошелька: [подпись, адрес]
  addresses?: [string, string][];
  notes?: string;
  /// остальные поля записи: у скрытого значения нет
  fields?: ItemField[];
  tags?: string[];
  group_id?: string;
  editable?: boolean;
};

export type ItemField = { name: string; label: string; value: string | null; protected: boolean };
export type Template = { kind: string; label: string; fields: { name: string; label: string; protected: boolean; hint: string }[] };
/// что можно скопировать или показать: основные поля или `field:<имя>` из карточки
export type FieldRef = 'username' | 'password' | 'totp' | 'notes' | `field:${string}`;
/// создание (без id, с kind) или правка записи: меняется только названное
export type Edit = { id?: string; kind?: string; title?: string; notes?: string; group?: string; tags?: string[]; set: [string, string][] };

export type Status = { connected: boolean; associated: boolean; locked: boolean; error?: string; reason?: 'host' | 'daemon' };

/// надёжность пароля из предложения сохранить: оценка zxcvbn 0..4, в скольких записях он уже есть,
/// сколько раз в утечках (null: проверка утечек выключена)
export type Strength = { score: number; reused: number; breached: number | null };
export type PendingSave = { site: string; username: string; password: string; state: 'new' | 'changed' | 'locked'; id?: string; strength?: Strength | null };

/// требования поля пароля на странице: генератор подстраивается под них
export type FieldRules = { passwordrules: string; minlength: number | null; maxlength: number | null; pattern: string };

/// карта или личные данные с отправленной формы; ключи как токены autocomplete
export type DataKind = 'card' | 'identity';
/// что показать в предложении сохранить карту или анкету: без номера и кода целиком
export type PendingData = { site: string; kind: DataKind; state: 'new' | 'changed'; title: string; sub: string };

/// результат «2FA с этой страницы»: код добавлен или нужно выбрать запись (секрет сюда не приходит)
export type OtpResult = { added: true; title: string; label: string } | { added: false; label: string; candidates: Login[] };

export type Msg =
  | { type: 'status' }
  /// панель на странице предъявляет одноразовый знак, выданный по щелчку на значке
  | { type: 'panelAuth'; token: string }
  | { type: 'associate' }
  | { type: 'classify'; fields: FieldInfo[] }
  | { type: 'logins'; tabId?: number }
  | { type: 'fill'; id: string; tabId?: number; quiet?: boolean; extra?: string[] }
  | { type: 'dataList'; kind: 'card' | 'identity' }
  | { type: 'dataFill'; id: string }
  | { type: 'copyOtp'; id: string }
  | { type: 'totp'; id: string; tabId?: number }
  | { type: 'generate'; rules?: FieldRules }
  | { type: 'generateWith'; options: GenOptions }
  | { type: 'fillNew'; password: string; tabId?: number }
  | { type: 'submitted'; username: string; password: string }
  | { type: 'pendingSave'; tabId?: number }
  | { type: 'save'; accept: boolean; tabId?: number; username?: string }
  | { type: 'neverSave'; tabId?: number }
  | { type: 'submittedData'; kind: DataKind; fields: Record<string, string> }
  | { type: 'pendingData' }
  | { type: 'saveData'; accept: boolean; kind: DataKind }
  | { type: 'otpFromPage'; tabId?: number; id?: string }
  | { type: 'autoOtp' }
  | { type: 'search'; query: string; filter?: Filter }
  | { type: 'facets' }
  | { type: 'lock' }
  | { type: 'delete'; id: string }
  | { type: 'edit'; edit: Edit }
  | { type: 'templates' }
  | { type: 'item'; id: string }
  | { type: 'copy'; id: string; field: FieldRef }
  | { type: 'reveal'; id: string; field: FieldRef }
  | { type: 'copyText'; text: string }
  | { type: 'theme' }
  | { type: 'openUnlock' }
  | { type: 'passkeyCreate'; options: unknown }
  | { type: 'passkeyList'; options: unknown }
  | { type: 'passkeyGet'; options: unknown; id: string };

/// Сообщения background → content script
export type ContentMsg =
  | { type: 'triggerFill' }
  | { type: 'fillWith'; username: string; password: string }
  | { type: 'fillOtp'; code: string }
  | { type: 'fillNew'; password: string }
  | { type: 'togglePanel'; token: string }
  /// пункт меню по правой кнопке мыши: поле берётся то, по которому щёлкнули
  | { type: 'ctx'; action: 'fill' | 'card' | 'identity' }
  | { type: 'ctx'; action: 'generate'; password: string }
  /// выбрать аккаунт для копирования; ответ: id или null
  | { type: 'choose'; logins: Login[]; title: string }
  | { type: 'notify'; text: string }
  | { type: 'showSave' }
  /// снимок вкладки для QR-кода 2FA: панель Keywarden на это время прячется
  | { type: 'panelHide'; hidden: boolean };

/// Параметры генератора как в keywarden-core::generator (mode: password | passphrase)
export type GenOptions =
  | { mode: 'password'; length: number; lower: boolean; upper: boolean; digits: boolean; symbols: boolean; exclude_ambiguous: boolean }
  | { mode: 'passphrase'; words: number; separator: string; capitalize: boolean; number: boolean };

export type Reply<T> = { ok: true; value: T } | { ok: false; code: string; error: string };
