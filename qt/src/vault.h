#pragma once
#include "daemon.h"
#include "codemodel.h"
#include "entrymodel.h"

#include <QTimer>
#include <QUrl>
#include <QVariantList>
#include <QVariantMap>

/// Состояние базы для окна: открыта ли, что выбрано слева, список и открытая запись.
class Vault : public QObject {
    Q_OBJECT
    Q_PROPERTY(bool connected READ connected NOTIFY changed)
    Q_PROPERTY(bool locked READ locked NOTIFY changed)
    Q_PROPERTY(QString message READ message NOTIFY changed)
    // идёт долгое действие (разблокировка, смена ключа, импорт, проверка): окно показывает полосу
    Q_PROPERTY(bool busy READ busy NOTIFY busyChanged)
    // базу можно открыть PIN-кодом прямо сейчас
    Q_PROPERTY(bool quickUnlock READ quickUnlock NOTIFY changed)
    // файл-ключ и YubiKey из конфига службы: подставляются при разблокировке сами
    Q_PROPERTY(QString keyHint READ keyHint NOTIFY changed)
    Q_PROPERTY(QString fileName READ fileName NOTIFY changed)
    Q_PROPERTY(int total READ total NOTIFY changed)
    Q_PROPERTY(EntryModel *entries READ entries CONSTANT)
    Q_PROPERTY(int count READ count NOTIFY changed)
    // список ещё показывает прежнюю выдачу: ответ на последний поиск не пришёл
    Q_PROPERTY(bool searching READ searching NOTIFY searchingChanged)
    // страница кодов 2FA: все коды сразу
    Q_PROPERTY(CodeModel *codes READ codes CONSTANT)
    Q_PROPERTY(int codeCount READ codeCount NOTIFY codesChanged)
    Q_PROPERTY(QVariantList groups READ groups NOTIFY sidebarChanged)
    Q_PROPERTY(QVariantList tags READ tags NOTIFY sidebarChanged)
    // что выбрано слева: "all", "kind", "group" или "tag" и значение (тип, id папки, тег)
    Q_PROPERTY(QString scope READ scope NOTIFY scopeChanged)
    Q_PROPERTY(QString scopeValue READ scopeValue NOTIFY scopeChanged)
    Q_PROPERTY(QString scopeTitle READ scopeTitle NOTIFY scopeChanged)
    // отбор поверх выбранной папки: тип записи и отмеченные теги действуют вместе с ней
    Q_PROPERTY(QString kindFilter READ kindFilter WRITE setKindFilter NOTIFY scopeChanged)
    Q_PROPERTY(QStringList tagFilter READ tagFilter NOTIFY scopeChanged)
    // избранное это тег с этим именем: так же его ставит импорт из Bitwarden
    Q_PROPERTY(QString favoriteTag READ favoriteTag CONSTANT)
    // порядок списка: manual (как в базе, меняется перетаскиванием), relevance, title, modified, created
    Q_PROPERTY(QString sort READ sort WRITE setSort NOTIFY scopeChanged)
    // открытая запись: id, kind, title, tint, letter, notes, fields, created, modified
    Q_PROPERTY(QVariantMap entry READ entry NOTIFY entryChanged)
    Q_PROPERTY(bool revealed READ revealed NOTIFY entryChanged)
    // кто ждёт разблокировки: причины для окна разблокировки
    Q_PROPERTY(QStringList waiters READ waiters NOTIFY waitersChanged)
    // базы: основная ("default") и профили; открытая сейчас
    Q_PROPERTY(QStringList profiles READ profiles NOTIFY changed)
    Q_PROPERTY(QString profile READ profile NOTIFY changed)
    // подписи типов записей на языке службы: kind -> подпись; пусто, пока служба не ответила
    Q_PROPERTY(QVariantMap kindLabels READ kindLabels NOTIFY templatesChanged)
    // папки для выбора в редакторе, вместе с корнем: id, label
    Q_PROPERTY(QVariantList groupChoices READ groupChoices NOTIFY sidebarChanged)
    // настройки этого компьютера (конфиг службы) и настройки самой базы
    Q_PROPERTY(QVariantMap prefs READ prefs NOTIFY settingsChanged)
    // отпечаток своего сертификата сервера WebDAV, который ждёт решения человека
    Q_PROPERTY(QString webdavCertificate READ webdavCertificate NOTIFY webdavCertificateChanged)
    // настройки ключа SSH для агента: {id, offer, confirm, only_hosts, hosts}
    Q_PROPERTY(QVariantMap sshOptions READ sshOptions NOTIFY sshOptionsChanged)
    Q_PROPERTY(QVariantMap database READ database NOTIFY settingsChanged)
    // связка ключей (Secret Service): enabled, owner, active, group
    Q_PROPERTY(QVariantMap keyring READ keyring NOTIFY settingsChanged)
    // сервер WebDAV: webdav_url, webdav_user, webdav_state, webdav_ok
    Q_PROPERTY(QVariantMap remote READ remote NOTIFY settingsChanged)
    // скрытие окна от записи экрана: enabled, supported, hint
    Q_PROPERTY(QVariantMap capture READ capture NOTIFY settingsChanged)
    // агент SSH для всех программ: state (off, active, relogin, overridden), other
    Q_PROPERTY(QVariantMap sshSetup READ sshSetup NOTIFY settingsChanged)
    // серверы SSH из базы и из ~/.ssh/config (alias, address, in_vault)
    Q_PROPERTY(QVariantList sshHosts READ sshHosts NOTIFY settingsChanged)
    Q_PROPERTY(QVariantList sshConfigHosts READ sshConfigHosts NOTIFY settingsChanged)
    // что лежит в ~/.ssh мимо базы: keys и hosts (числа), names (для «не напоминать»)
    Q_PROPERTY(QVariantMap sshOutside READ sshOutside NOTIFY settingsChanged)
    // доступ программ к секретам: trusted (кому выдано «всегда») и journal
    Q_PROPERTY(QVariantMap access READ access NOTIFY settingsChanged)
    // журнал синхронизации: records, held (входящая версия ждёт решения), folder, db_path
    Q_PROPERTY(QVariantMap sync READ sync NOTIFY settingsChanged)
    // приватные ключи в ~/.ssh: path, comment, fingerprint, algorithm, in_vault
    Q_PROPERTY(QVariantList sshKeys READ sshKeys NOTIFY settingsChanged)
    Q_PROPERTY(bool autostart READ autostart NOTIFY settingsChanged)
    // языки окон (code, name) и сохранённый выбор; пусто: как в системе
    Q_PROPERTY(QVariantList languages READ languages CONSTANT)
    Q_PROPERTY(QString language READ language NOTIFY settingsChanged)
    // резервные копии базы: name, when, size, kind
    Q_PROPERTY(QVariantList backups READ backups NOTIFY settingsChanged)
    // отчёт о паролях: счётчики и записи с проблемами; пусто, пока не запрошен
    Q_PROPERTY(QVariantMap health READ health NOTIFY healthChanged)
    Q_PROPERTY(bool healthBusy READ healthBusy NOTIFY healthChanged)
    // код 2FA открытой записи: code, remaining, period; пусто, если кода нет
    Q_PROPERTY(QVariantMap totp READ totp NOTIFY totpChanged)

public:
    explicit Vault(QObject *parent = nullptr);
    bool connected() const { return daemon_.isOpen(); }
    bool locked() const { return locked_; }
    QString message() const { return message_; }
    bool busy() const { return busy_ > 0; }
    bool quickUnlock() const { return quickUnlock_; }
    QString keyHint() const;
    QString fileName() const { return fileName_; }
    int total() const { return total_; }
    EntryModel *entries() { return &entries_; }
    int count() const { return entries_.rowCount(); }
    bool searching() const { return answered_ != searches_; }
    CodeModel *codes() { return &codes_; }
    int codeCount() const { return codes_.rowCount(); }
    /// Показать коды (страница открыта) с отбором по тексту или перестать их обновлять.
    Q_INVOKABLE void watchCodes(bool on, const QString &query = {});
    QVariantList groups() const { return groups_; }
    QVariantList tags() const { return tags_; }
    QString scope() const { return scope_; }
    QString scopeValue() const { return scopeValue_; }
    QString scopeTitle() const { return scopeTitle_; }
    QString kindFilter() const { return kindFilter_; }
    void setKindFilter(const QString &kind);
    QStringList tagFilter() const { return tagFilter_; }
    QString favoriteTag() const;
    /// Добавить тег к отбору или снять его.
    Q_INVOKABLE void toggleTag(const QString &tag);
    QString sort() const { return sort_; }
    void setSort(const QString &sort);
    /// Расставить записи по выбранному порядку; manual и relevance оставляют порядок службы.
    static QJsonArray sorted(QJsonArray entries, const QString &sort);
    QVariantMap entry() const { return entry_; }
    bool revealed() const { return revealed_; }
    QVariantMap totp() const { return totp_; }
    QVariantList groupChoices() const { return groupChoices_; }
    QVariantList backups() const { return backups_; }
    QVariantMap keyring() const { return keyring_; }
    QVariantMap remote() const { return remote_; }
    QVariantMap sync() const { return sync_; }
    QVariantMap capture() const { return capture_; }
    QVariantMap sshSetup() const { return sshSetup_; }
    QVariantList sshHosts() const { return sshHosts_; }
    QVariantList sshConfigHosts() const { return sshConfigHosts_; }
    QVariantMap access() const { return access_; }
    QVariantMap sshOutside() const;
    QVariantList sshKeys() const { return sshKeys_; }
    bool autostart() const { return autostart_; }
    QVariantList languages() const;
    QString language() const;
    QVariantMap health() const { return health_; }
    bool healthBusy() const { return healthBusy_; }
    QVariantMap prefs() const { return prefs_.toVariantMap(); }
    QVariantMap sshOptions() const { return sshOptions_; }
    QString webdavCertificate() const { return webdavCertificate_; }
    QVariantMap database() const { return database_.toVariantMap(); }

    Q_INVOKABLE void unlock(const QString &password);
    Q_INVOKABLE void unlockPin(const QString &pin);
    /// Создать новую базу в файле и сразу открыть её.
    Q_INVOKABLE void create(const QUrl &file, const QString &password);
    /// Что получится из введённого для 2FA (секрет или otpauth://): ответ сигналом otpPreviewed.
    Q_INVOKABLE void previewOtp(const QString &input);
    Q_INVOKABLE void setOtp(const QString &value);
    /// Найти QR-код 2FA в картинке из файла или, без файла, из буфера обмена.
    Q_INVOKABLE void scanOtp(const QUrl &file);
    Q_INVOKABLE void lock();
    /// Открыть терминал с ssh к серверу записи «Ключ SSH».
    Q_INVOKABLE void sshConnect(const QString &id);
    /// Напечатать запись в окно, из которого вызвали лаунчер.
    Q_INVOKABLE void autotype(const QString &id);
    Q_INVOKABLE void search(const QString &query);
    Q_INVOKABLE void setScope(const QString &scope, const QString &value, const QString &title);
    Q_INVOKABLE void open(const QString &id);
    /// Закрыть карточку: открытой записи в списке больше нет.
    Q_INVOKABLE void close();
    /// Показать или снова скрыть защищённые поля открытой записи.
    Q_INVOKABLE void setRevealed(bool revealed);
    /// Скопировать поле записи в буфер (служба сама очистит его по таймеру).
    Q_INVOKABLE void copy(const QString &id, const QString &field);

    QVariantMap kindLabels() const;
    QStringList waiters() const { return waiters_; }
    /// Спросить у службы, кто ждёт разблокировки.
    Q_INVOKABLE void loadWaiters();
    QStringList profiles() const;
    QString profile() const { return profile_; }
    /// Переключиться на другую базу: у каждой своя служба.
    Q_INVOKABLE void switchProfile(const QString &name);
    /// Имена профилей из каталога конфигов (без основной базы).
    static QStringList profilesIn(const QString &dir);
    /// Сменить ключ базы: пароль и, если заданы, файлы-ключи (пути). Пустой новый пароль
    /// при заданном файле-ключе значит «только файл».
    /// `yubikey`: слот нового YubiKey ("2" или "2:серийный"); пусто: оставить как есть.
    Q_INVOKABLE void changeKey(const QString &current, const QString &next, const QUrl &newKeyfile,
                               const QString &yubikey = {});
    /// Создать новый файл-ключ.
    Q_INVOKABLE void generateKeyfile(const QUrl &file);
    /// Ссылка otpauth:// открытой записи в буфер (для переноса в другое приложение).
    Q_INVOKABLE void copyOtpUri();
    /// Найти записи для выбора в окне (перенос 2FA): ответ сигналом lookedUp.
    Q_INVOKABLE void lookup(const QString &query);
    /// Перенести 2FA открытой записи в другую запись; у открытой код убирается.
    Q_INVOKABLE void moveOtp(const QString &toId);
    /// Все коды 2FA в файл для приложения 2FAS.
    Q_INVOKABLE void exportTwoFas(const QUrl &file);
    /// Открыть приложение кошелька.
    Q_INVOKABLE void openWallet();
    /// Черновик новой записи такого типа; редактор получит его сигналом editorReady.
    Q_INVOKABLE void compose(const QString &kind);
    /// Черновик открытой записи с раскрытыми значениями; `kind`: сменить тип записи.
    Q_INVOKABLE void edit(const QString &kind = {});
    /// Оценить пароль из редактора: ответ сигналом rated (0..4).
    Q_INVOKABLE void rate(const QString &password, const QStringList &hints, const QString &entry = {});
    Q_INVOKABLE void save(const QVariantMap &draft);
    /// Удалить запись: она уходит в корзину базы.
    Q_INVOKABLE void remove(const QString &id);
    /// Удалить несколько записей разом.
    Q_INVOKABLE void removeMany(const QStringList &ids);
    // удалить навсегда всё из корзины (спросит через confirmForever)
    Q_INVOKABLE void emptyBin(const QString &binId);
    // аварийный лист в PDF: файл базы, ключ, пустые поля для пароля и сид-фразы
    Q_INVOKABLE void saveEmergencyKit(const QUrl &file);
    // ответ на confirmForever: удалить отложенные записи или забыть о них
    Q_INVOKABLE void confirmRemove();
    Q_INVOKABLE void cancelRemove();
    /// Вернуть последние удалённые записи из корзины туда, где они лежали.
    Q_INVOKABLE void undoRemove();
    /// Переложить несколько записей в папку или добавить им тег.
    Q_INVOKABLE void moveMany(const QStringList &ids, const QString &groupId);
    Q_INVOKABLE void tagMany(const QStringList &ids, const QString &tag);
    /// Проверить пароли; `breaches`: ещё и по утечкам (уходит в сеть, k-анонимность).
    Q_INVOKABLE void checkHealth(bool breaches);
    Q_INVOKABLE void addGroup(const QString &parentId, const QString &name);
    Q_INVOKABLE void renameGroup(const QString &id, const QString &name);
    /// Удалить папку: вместе с записями она уходит в корзину базы.
    Q_INVOKABLE void removeGroup(const QString &id);
    Q_INVOKABLE void duplicate(const QString &id);
    /// Переложить запись в другую папку.
    Q_INVOKABLE void moveEntry(const QString &id, const QString &groupId);
    /// Ручной порядок: поставить запись перед другой или после неё.
    Q_INVOKABLE void reorderEntry(const QString &id, const QString &targetId, bool after);
    /// Добавить тег записи (перетаскиванием на тег).
    Q_INVOKABLE void tagEntry(const QString &id, const QString &tag);
    Q_INVOKABLE void untagEntry(const QString &id, const QString &tag);
    /// QR-код 2FA открытой записи; ответ приходит сигналом otpQrReady.
    Q_INVOKABLE void requestOtpQr();
    Q_INVOKABLE void renameTag(const QString &from, const QString &to);
    Q_INVOKABLE void removeTag(const QString &tag);
    /// Сохранить вложение открытой записи в файл.
    Q_INVOKABLE void saveAttachment(const QString &name, const QUrl &file);
    Q_INVOKABLE void addAttachment(const QUrl &file);
    Q_INVOKABLE void removeAttachment(const QString &name);
    /// Вернуть открытую запись к версии из истории.
    Q_INVOKABLE void restoreHistory(int index);
    /// Задать PIN (нужен мастер-пароль) или убрать его пустым `pin`.
    Q_INVOKABLE void setPin(const QString &pin, const QString &password);
    Q_INVOKABLE void restoreBackup(const QString &name);
    Q_INVOKABLE void setKeyring(bool enabled);
    /// Перенести секреты из прежней связки ключей (gnome-keyring, KeePassXC).
    Q_INVOKABLE void migrateKeyring();
    /// Подключить сервер WebDAV; пустой адрес отключает.
    Q_INVOKABLE void setWebdav(const QString &url, const QString &user, const QString &password);
    Q_INVOKABLE void setLanguage(const QString &code);
    Q_INVOKABLE void setAutostart(bool enabled);
    /// Окно выбора файла показывает портал рабочего стола, а он отказывает процессу, память
    /// которого закрыта от чтения. На время открытого окна защита снимается и возвращается.
    Q_INVOKABLE void allowPortal(bool allow);
    /// Скрыть окна Keywarden от записи и демонстрации экрана.
    Q_INVOKABLE void setCapture(bool hidden);
    /// Прописать агент SSH для всех программ сессии или убрать.
    Q_INVOKABLE void setSshSetup(bool enabled);
    /// Перенести серверы из ~/.ssh/config в записи «Сервер SSH».
    Q_INVOKABLE void importSshConfig();
    Q_INVOKABLE void loadSshOptions(const QString &id);
    // name: offer, confirm или only_hosts
    Q_INVOKABLE void setSshOption(const QString &id, const QString &name, bool on);
    Q_INVOKABLE void setSshHosts(const QString &id, const QString &hosts);
    /// Отозвать «всегда» у программы.
    Q_INVOKABLE void revokeAccess(const QString &key);
    /// Подобрать стойкость шифрования базы под этот компьютер (около секунды на разблокировку).
    Q_INVOKABLE void tuneKdf();
    /// Перенести файл базы в папку (например, в папку Syncthing).
    Q_INVOKABLE void moveDatabase(const QUrl &folder);
    /// Слить в базу другую её копию.
    Q_INVOKABLE void mergeFile(const QUrl &file, const QString &password);
    /// Сохранить копию базы под другим паролем.
    Q_INVOKABLE void saveCopy(const QUrl &file, const QString &password);
    /// Повторить самопроверку обмена в сети.
    Q_INVOKABLE void checkLan();
    /// Перенести ключи из ~/.ssh в базу; `remove`: стереть файлы после переноса.
    Q_INVOKABLE void migrateSshKeys(const QStringList &paths, bool remove);
    /// Принять или отклонить входящую версию базы, которая ждёт подтверждения.
    Q_INVOKABLE void decideSync(bool accept);
    /// Откатить слияние из журнала.
    Q_INVOKABLE void revertSync(qulonglong id);
    // файл базы и WebDAV сейчас, не дожидаясь обхода
    Q_INVOKABLE void syncNow();
    // доверять показанному сертификату сервера (true) или отказаться
    Q_INVOKABLE void answerWebdavCertificate(bool trust);
    /// Разрешить или запретить обмен в сети, в которой компьютер сейчас.
    Q_INVOKABLE void trustNetwork(bool on);
    /// Показать код для передачи базы на новый компьютер или отменить передачу.
    Q_INVOKABLE void offerVault(bool on);
    /// Получить базу с другого компьютера по коду в папку.
    Q_INVOKABLE void receiveVault(const QString &code, const QUrl &folder);
    Q_INVOKABLE void moveGroup(const QString &id, const QString &parentId);
    Q_INVOKABLE void reorderGroup(const QString &id, const QString &targetId, bool after);
    /// Не показывать запись в проверке паролей (или вернуть).
    Q_INVOKABLE void excludeFromHealth(const QString &id, bool exclude);
    /// Скачать значок сайта открытой записи (запрос в сеть, только по кнопке) или убрать его.
    Q_INVOKABLE void fetchIcon(bool fetch);
    /// Отделить 2FA открытой записи в отдельную запись.
    Q_INVOKABLE void detachOtp();
    /// Новый ключ SSH в базе: `algorithm` это ed25519, ecdsa или rsa.
    Q_INVOKABLE void generateSshKey(const QString &title, const QString &algorithm, bool confirm);
    /// Ключ SSH из файла; `passphrase`: пароль ключа, если он зашифрован.
    Q_INVOKABLE void importSshKey(const QString &title, const QUrl &file,
                                  const QString &passphrase, bool confirm);
    Q_INVOKABLE void exportCsv(const QUrl &file);
    /// Импорт в новую папку; формат по расширению файла.
    Q_INVOKABLE void importFile(const QUrl &file, const QString &password);
    Q_INVOKABLE void exportBitwarden(const QUrl &file);
    /// Формат импорта по имени файла: csv, keepass, bitwarden или two_fas.
    static QString importFormat(const QString &fileName);
    /// Прочитать настройки заново (при открытии страницы настроек).
    Q_INVOKABLE void loadSettings();
    /// Изменить одну настройку компьютера и сразу сохранить.
    Q_INVOKABLE void setPref(const QString &key, const QVariant &value);
    /// Изменить одну настройку базы и сразу сохранить.
    Q_INVOKABLE void setDatabase(const QString &key, const QVariant &value);
    /// Новый пароль или парольная фраза; ответ придёт сигналом generated.
    Q_INVOKABLE void generate(const QVariantMap &options);
    /// Скопировать текст с автоочисткой буфера и записью в историю генератора.
    Q_INVOKABLE void copyText(const QString &value, bool remember = true);

    using Template = QList<QVariantMap>;
    /// Подпись поля: из шаблона типа, иначе общая для известных имён.
    static QString fieldLabel(const Template &fields, const QString &name);
    /// Карточка записи из ответа службы на get.
    static QVariantMap describe(const QJsonObject &detail, const Template &fields);
    /// Черновик для редактора: поля шаблона (со значениями записи) и её собственные поля.
    static QVariantMap draft(const QJsonObject &detail, const Template &fields,
                             const QString &kind, const QString &groupId);
    /// Привязки автоввода к окнам как текст: строка «шаблон заголовка = последовательность».
    static QString windowsText(const QJsonArray &windows);
    static QJsonArray windowsFrom(const QString &text);
    /// Изменения для службы из черновика редактора.
    static QJsonObject patch(const QVariantMap &draft);

signals:
    void changed();
    /// сообщение для всплывающей строки; ошибка остаётся на экране, пока её не закроют;
    /// `undo`: у сообщения есть кнопка «Отменить» (после удаления)
    void notice(const QString &text, bool error, bool undo);
    void searchingChanged();
    // среди удаляемых есть записи, которые уйдут насовсем (из корзины или без корзины)
    void confirmForever(int count);
    void sshOptionsChanged();
    void webdavCertificateChanged();
    void busyChanged();
    /// копирование или автоввод удались: лаунчеру пора закрыться
    void delivered();
    void sidebarChanged();
    void scopeChanged();
    void entryChanged();
    void totpChanged();
    void settingsChanged();
    void templatesChanged();
    void waitersChanged();
    void codesChanged();
    void healthChanged();
    void editorReady(const QVariantMap &draft);
    void saved();
    void generated(const QString &value, double bits);
    // reused: названия других записей с этим паролем (до трёх), count: сколько их всего
    void rated(int score, const QStringList &reused, int count);
    /// `code` пуст, если из введённого код не получается; тогда `error` говорит почему
    void otpPreviewed(const QString &code, const QString &error);
    void otpScanned(const QString &text);
    /// записи для выбора: id, title, username
    void lookedUp(const QVariantList &entries);
    void otpQrReady(int size, const QString &cells);

private:
    void refresh();
    void loadSidebar();
    void loadEntry();
    void loadTotp();
    void loadTemplates();
    Template templateOf(const QString &kind) const;
    void say(const QString &message);
    /// Текст ошибки из ответа службы или пусто; запоминает его, чтобы say() отличил ошибку.
    QString errorOf(const QJsonObject &reply);
    /// Запрос, который идёт секунды: на его время окно показывает, что занято.
    void callLong(const QJsonObject &request, Daemon::Reply reply);
    QString lastError_;
    int busy_ = 0;
    int portals_ = 0;
    // что удалили последним: (id записи, id папки, где она лежала)
    QList<std::pair<QString, QString>> removed_;
    // ждут ответа на confirmForever: id -> путь папки
    QHash<QString, QString> pendingRemove_;
    QTimer refreshTimer_;
    void addTag(const QString &id, const QString &tag);
    QString binPath_;
    bool removesForever(const QString &groupPath) const;

    Daemon daemon_;
    EntryModel entries_;
    CodeModel codes_;
    QTimer codeTimer_;
    bool codesShown_ = false;
    QString codeQuery_;
    void loadCodes();
    void askCode(const QString &id);
    bool locked_ = true;
    bool quickUnlock_ = false;
    QString message_, fileName_, query_, keyfile_, yubikey_, profile_ = "default";
    int total_ = 0;
    QVariantList groups_, tags_, groupChoices_;
    QString kindFilter_;
    QStringList tagFilter_;
    // путь папки -> id: в карточке записи папка задана путём, а служба ждёт id
    QHash<QString, QString> groupIds_;
    QHash<QString, QVariantMap> templates_;
    // как пришли от службы: при сохранении уходят целиком, вместе с полями, которых окно не знает
    QJsonObject prefs_, database_;
    QVariantMap sshOptions_;
    // запрос подключения WebDAV (с паролем) живёт только до ответа про сертификат
    QJsonObject pendingWebdav_;
    QString webdavCertificate_;
    void sendWebdav(const QJsonObject &request);
    void sshOptionsCall(const QJsonObject &request, const QString &id);
    QVariantMap health_;
    bool healthBusy_ = false;
    /// Запрос, после которого служба сама сообщит об изменении; ошибку показываем.
    void change(const QJsonObject &request);
    /// То же, но с сообщением об успехе.
    void perform(const QJsonObject &request, const QString &done);
    QVariantList backups_;
    QStringList waiters_;
    QVariantMap keyring_, remote_, sync_, capture_, sshSetup_, access_;
    QVariantList sshHosts_, sshConfigHosts_;
    /// Состояние синхронизации для главного окна: читается и вне настроек.
    void loadSync();
    /// Ключи и серверы SSH вне базы: нужны главному окну для напоминания.
    void loadSshOutside();
    QVariantList sshKeys_;
    bool autostart_ = false;
    /// Запрос создал запись: открыть её и сообщить.
    void created(const QJsonObject &request, const QString &done);
    QString scope_ = "all", scopeValue_, scopeTitle_, sort_ = "manual";
    QString openId_;
    QVariantMap entry_, totp_;
    bool revealed_ = false;
    QTimer totpTimer_;
    // показанные секреты прячутся сами: окно могли оставить открытым
    QTimer hideTimer_;
    // номер последнего поиска: ответы на более ранние уже не нужны
    quint64 searches_ = 0;
    // номер поиска, чей ответ уже в списке
    quint64 answered_ = 0;
};
