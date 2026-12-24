// Ключи доступа: перехват navigator.credentials.create/get в мире страницы (MAIN).
// Здесь нет ни ключей, ни решений: опции уходят изолированному content script → background →
// keywardend, который проверяет rpId по адресу вкладки (а не по словам страницы) и спрашивает
// пользователя. Если Keywarden не может или пользователь отказался, работает обычный WebAuthn
// браузера (аппаратные ключи, телефон).
export default defineContentScript({
  matches: ['https://*/*', 'http://localhost/*', 'http://127.0.0.1/*'],
  world: 'MAIN',
  runAt: 'document_start',
  main() {
    const creds = navigator.credentials;
    if (!creds || typeof window.PublicKeyCredential === 'undefined') return;
    const origCreate = creds.create.bind(creds);
    const origGet = creds.get.bind(creds);

    const toB64u = (buf: ArrayBuffer | ArrayBufferView) => {
      const bytes = buf instanceof ArrayBuffer ? new Uint8Array(buf) : new Uint8Array(buf.buffer, buf.byteOffset, buf.byteLength);
      let s = '';
      for (const b of bytes) s += String.fromCharCode(b);
      return btoa(s).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
    };
    const fromB64u = (s: string): ArrayBuffer => {
      const bin = atob(s.replace(/-/g, '+').replace(/_/g, '/') + '='.repeat((4 - (s.length % 4)) % 4));
      const out = new Uint8Array(bin.length);
      for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
      return out.buffer;
    };
    // буферы → base64url, всё остальное как есть (JSON для передачи)
    const serialize = (v: any): any => {
      if (v instanceof ArrayBuffer || ArrayBuffer.isView(v)) return toB64u(v as any);
      if (Array.isArray(v)) return v.map(serialize);
      if (v && typeof v === 'object') return Object.fromEntries(Object.entries(v).filter(([, x]) => typeof x !== 'function').map(([k, x]) => [k, serialize(x)]));
      return v;
    };

    const pending = new Map<string, (r: any) => void>();
    // изолированный скрипт расширения грузится только к document_idle (а в чужом фрейме молчит):
    // до его сигнала запрос не отправляем, иначе он потеряется и сайт будет ждать вечно
    let bridge: 'waiting' | 'ready' | 'off' = 'waiting';
    const waiters: (() => void)[] = [];
    window.addEventListener('message', (e) => {
      if (e.source !== window) return;
      if (e.data?.kw === 'passkey-ready' || e.data?.kw === 'passkey-off') {
        bridge = e.data.kw === 'passkey-ready' ? 'ready' : 'off';
        waiters.splice(0).forEach((wake) => wake());
        return;
      }
      if (e.data?.kw !== 'passkey-result') return;
      pending.get(e.data.id)?.(e.data);
      pending.delete(e.data.id);
    });
    const ask = async (kind: 'create' | 'get', options: any): Promise<any> => {
      if (bridge === 'waiting') await new Promise<void>((wake) => { waiters.push(wake); setTimeout(wake, 3000); });
      // Keywarden здесь не работает: сразу обычный WebAuthn браузера
      if (bridge !== 'ready') return { fallback: true };
      return new Promise<any>((resolve) => {
        const id = crypto.randomUUID();
        pending.set(id, resolve);
        window.postMessage({ kw: 'passkey-request', id, kind, options }, location.origin);
      });
    };

    const toCredential = (j: any, kind: 'create' | 'get') => {
      const r = j.response;
      const response: any =
        kind === 'create'
          ? {
              clientDataJSON: fromB64u(r.clientDataJSON),
              attestationObject: fromB64u(r.attestationObject),
              getTransports: () => r.transports ?? [],
              getAuthenticatorData: () => fromB64u(r.authenticatorData),
              getPublicKey: () => fromB64u(r.publicKey),
              getPublicKeyAlgorithm: () => r.publicKeyAlgorithm,
            }
          : {
              clientDataJSON: fromB64u(r.clientDataJSON),
              authenticatorData: fromB64u(r.authenticatorData),
              signature: fromB64u(r.signature),
              userHandle: r.userHandle ? fromB64u(r.userHandle) : null,
            };
      Object.setPrototypeOf(response, kind === 'create' ? AuthenticatorAttestationResponse.prototype : AuthenticatorAssertionResponse.prototype);
      const cred: any = {
        id: j.id,
        rawId: fromB64u(j.rawId),
        type: 'public-key',
        authenticatorAttachment: 'platform',
        response,
        getClientExtensionResults: () => ({}),
        toJSON: () => j,
      };
      Object.setPrototypeOf(cred, PublicKeyCredential.prototype);
      return cred;
    };

    creds.create = async function (options?: CredentialCreationOptions) {
      if (!options?.publicKey) return origCreate(options);
      const r = await ask('create', serialize(options.publicKey));
      if (r.fallback) return origCreate(options);
      if (!r.ok) throw new DOMException(r.error, r.name ?? 'NotAllowedError');
      return toCredential(r.credential, 'create');
    };

    // Условный вход (mediation: 'conditional'): никаких окон, ключи Keywarden появляются в меню под
    // полем логина. Обещание ждёт, пока человек выберет ключ там или в подсказках самого браузера
    // (аппаратный ключ, телефон): кто первым, тот и ответ, второй запрос отменяется.
    let dropConditional: (() => void) | null = null;
    const conditional = async (options: CredentialRequestOptions): Promise<Credential | null> => {
      if (bridge === 'waiting') await new Promise<void>((wake) => { waiters.push(wake); setTimeout(wake, 3000); });
      if (bridge !== 'ready') return origGet(options);
      const signal = options.signal;
      if (signal?.aborted) throw signal.reason ?? new DOMException('The operation was aborted.', 'AbortError');
      const native = new AbortController();
      const id = crypto.randomUUID();
      return new Promise<Credential | null>((resolve, reject) => {
        let done = false;
        const finish = (settle: () => void) => {
          if (done) return;
          done = true;
          pending.delete(id);
          native.abort();
          signal?.removeEventListener('abort', onAbort);
          if (dropConditional === abort) dropConditional = null;
          window.postMessage({ kw: 'passkey-cancel', id }, location.origin);
          settle();
        };
        const abort = () => finish(() => reject(new DOMException('The operation was aborted.', 'AbortError')));
        const onAbort = () => finish(() => reject(signal!.reason ?? new DOMException('The operation was aborted.', 'AbortError')));
        signal?.addEventListener('abort', onAbort);
        dropConditional = abort;
        // Keywarden отвечает только выбранным ключом; отказ в окне подтверждения запрос не завершает
        pending.set(id, (r) => r.ok && finish(() => resolve(toCredential(r.credential, 'get'))));
        window.postMessage({ kw: 'passkey-request', id, kind: 'conditional', options: serialize(options.publicKey) }, location.origin);
        origGet({ ...options, signal: native.signal }).then(
          (c) => finish(() => resolve(c)),
          // браузер не умеет условный вход или его отменили мы: ждём выбора в Keywarden
          () => {},
        );
      });
    };

    creds.get = async function (options?: CredentialRequestOptions) {
      if (!options?.publicKey) return origGet(options);
      // новый запрос отменяет ждущий условный, как в браузерах
      dropConditional?.();
      if (options.mediation === 'conditional') return conditional(options);
      const r = await ask('get', serialize(options.publicKey));
      if (r.fallback) return origGet(options);
      if (!r.ok) throw new DOMException(r.error, r.name ?? 'NotAllowedError');
      return toCredential(r.credential, 'get');
    };
  },
});
