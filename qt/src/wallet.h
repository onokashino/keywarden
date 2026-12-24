#pragma once
#include <QHash>
#include <QJSValue>
#include <QJsonArray>
#include <QJsonObject>
#include <QObject>
#include <QUrl>
#include <QProcess>
#include <QVariantList>
#include <QVariantMap>
#include <functional>

/// Кошелёк для окон на QML. Вся работа с сетями идёт в службе keywarden-walletd: окно
/// запускает её рядом с собой и говорит с ней строками JSON через её ввод и вывод.
/// Сид-фраз и ключей здесь нет: подписывает keywardend.
class Wallet : public QObject {
    Q_OBJECT
    // служба кошелька запущена и отвечает
    Q_PROPERTY(bool running READ running NOTIFY changed)
    // почему служба не работает; пусто, когда всё в порядке
    Q_PROPERTY(QString failure READ failure NOTIFY changed)
    Q_PROPERTY(QVariantList wallets READ wallets NOTIFY changed)
    Q_PROPERTY(QString walletId READ walletId NOTIFY changed)
    // сети открытого кошелька: id, name, symbol, state, text, fiat, address, receive, addresses
    Q_PROPERTY(QVariantList networks READ networks NOTIFY networksChanged)
    // состояние Tor: status (starting, ready, failed) и error
    Q_PROPERTY(QVariantMap tor READ tor NOTIFY changed)
    Q_PROPERTY(bool testnet READ testnet NOTIFY changed)
    // в каких деньгах показывается стоимость (usd, eur, rub); пусто: не показывается
    Q_PROPERTY(QString fiat READ fiat NOTIFY changed)
    // перевод, который сейчас собирается: coin, state (preparing, edit, busy, auth, done),
    // rates, coins, available, plan, planError, stage, error, pin, txid
    Q_PROPERTY(QVariantMap sending READ sending NOTIFY sendingChanged)
    // настройки кошелька, как их отдаёт служба; пусто, пока экран настроек не открывали
    Q_PROPERTY(QVariantMap settings READ settings NOTIFY settingsChanged)
    /// Стейкинг открытой сети: ответ службы, а пока его нет, `loading` или `error`.
    Q_PROPERTY(QVariantMap staking READ staking NOTIFY stakingChanged)
    // разрешения тратить токены: {coin, loading, error, items, own}
    Q_PROPERTY(QVariantMap approvals READ approvals NOTIFY approvalsChanged)
    /// Обмен открытой сети: что на что меняется, свои адреса назначения и последняя оценка.
    Q_PROPERTY(QVariantMap swapping READ swapping NOTIFY swappingChanged)
    // показывать в списке и сети без монет (из настроек)
    Q_PROPERTY(bool showEmpty READ showEmpty NOTIFY changed)

public:
    explicit Wallet(QObject *parent = nullptr);
    ~Wallet() override;

    bool running() const { return process_.state() == QProcess::Running; }
    QString failure() const { return failure_; }
    QVariantList wallets() const { return wallets_; }
    QString walletId() const { return walletId_; }
    QVariantList networks() const { return networks_; }
    QVariantMap tor() const { return tor_; }
    bool testnet() const { return testnet_; }
    QString fiat() const { return fiat_; }
    QVariantMap sending() const { return sending_; }
    QVariantMap settings() const { return settings_; }
    QVariantMap staking() const { return staking_; }
    QVariantMap approvals() const { return approvals_; }
    QVariantMap swapping() const { return swapping_; }
    bool showEmpty() const { return showEmpty_; }

    /// Запустить службу (если ещё не запущена) и спросить список кошельков.
    /// Спросить список кошельков. `rescan`: заодно опросить сети открытого кошелька.
    Q_INVOKABLE void load(bool rescan = true);
    Q_INVOKABLE void open(const QString &id);
    /// Спросить балансы заново: одной сети или всех (пустая строка).
    Q_INVOKABLE void refresh(const QString &coin = {});
    /// QR-код текста (адрес, ссылка на оплату); ответ приходит сигналом qrReady.
    Q_INVOKABLE void requestQr(const QString &text);
    /// Спросить службу и отдать ответ функции окна: поля ответа или `error`. Для команд,
    /// которым не нужно своё состояние в окне.
    Q_INVOKABLE void ask(const QVariantMap &request, const QJSValue &callback);
    /// Запустить окно заново: хранилище ключей выбирается при запуске службы.
    Q_INVOKABLE void restart();
    /// Вид адреса сети: segwit, nested, legacy. Сеть спрашивается заново.
    Q_INVOKABLE void setScript(const QString &coin, const QString &script);
    /// Сдвинуть номер счёта сети (на +1 или -1).
    Q_INVOKABLE void shiftAccount(const QString &coin, int by);
    /// Ещё один адрес у сети с одним адресом на счёт.
    Q_INVOKABLE void addAddress(const QString &coin);
    Q_INVOKABLE void loadSettings();
    /// Поменять настройку кошелька: служба сохраняет её и отвечает настройками целиком.
    Q_INVOKABLE void setSetting(const QString &key, const QVariant &value);
    Q_INVOKABLE void showNetwork(const QString &coin, bool on);
    /// Свой сервер сети или сервер истории; пустой адрес возвращает сервер по умолчанию.
    Q_INVOKABLE void setServer(const QString &coin, const QString &url, bool history);
    /// Замерить открытые серверы сети через Tor; ответ сигналом serversPinged.
    Q_INVOKABLE void pingServers(const QString &coin);
    Q_INVOKABLE void newIdentity();
    Q_INVOKABLE void unfreezeAll();
    Q_INVOKABLE void renameWallet(const QString &title);
    Q_INVOKABLE void deleteWallet();
    /// Настройки Keywarden: spend_auth (bool), autolock_minutes (число).
    Q_INVOKABLE void setKeywardenPrefs(const QVariantMap &prefs);
    /// Сид-фраза открытого кошелька; `secret` пуст при первой попытке, затем PIN или пароль.
    /// Ответ сигналом seedReady: phrase и seconds, либо need_auth, либо error.
    Q_INVOKABLE void requestSeed(const QString &secret, bool byPin);
    /// Скопировать фразу: буфер обмена заполняет и чистит сам Keywarden.
    Q_INVOKABLE void copySeed();
    /// Создать фразу нового кошелька (12 или 24 слова); приходит сигналом generated.
    Q_INVOKABLE void generate(int words);
    /// Отмена создания: служба забывает несохранённую фразу.
    Q_INVOKABLE void forgetGenerated();
    /// Что служба узнаёт во введённой фразе или ключе; ответ сигналом seedChecked.
    Q_INVOKABLE void checkSeed(const QString &text);
    /// Сохранить кошелёк: mode (new, import, watch), title, passphrase, text.
    Q_INVOKABLE void createWallet(const QVariantMap &draft);
    /// Открыть перевод: служба спрашивает у сети монеты счёта и комиссии.
    /// `fromIndex`: номер адреса счёта, с которого идёт перевод (Ethereum, BNB).
    Q_INVOKABLE void prepareSend(const QString &coin, int fromIndex = 0);
    /// Ускорить или отменить перевод, который ждёт в очереди сети (Ethereum, BNB).
    Q_INVOKABLE void replaceSend(bool cancel);
    /// Спросить стейкинг адреса; `keep`: прежний ответ остаётся на экране, пока идёт новый.
    Q_INVOKABLE void loadStake(const QString &coin, int fromIndex, bool keep);
    /// Операция стейкинга: дальше она идёт как перевод без формы (подпись, отправка).
    Q_INVOKABLE void stakeAct(const QVariantMap &request);
    Q_INVOKABLE void openSwap(const QString &coin, int fromIndex);
    /// Спросить оценку по форме: ответ ложится в swapping.quote или swapping.quoteError.
    Q_INVOKABLE void quoteSwap(const QVariantMap &form);
    /// Завести ещё один свой адрес в сети назначения.
    Q_INVOKABLE void moreSwap(const QString &to);
    /// Обменять по последней оценке: дальше как перевод без формы (подпись, отправка).
    Q_INVOKABLE void goSwap();
    /// Адресаты сети открытого перевода; `address`: что набрано в поле «Кому».
    Q_INVOKABLE void checkContact(const QString &address);
    Q_INVOKABLE void saveContact(const QString &name, const QString &address);
    Q_INVOKABLE void forgetContact(const QString &name, const QString &address);
    /// Заменить перевод из истории (Bitcoin, Litecoin): формы у такой замены нет.
    Q_INVOKABLE void replaceStuck(const QString &coin, const QString &txid, bool cancel);
    // ускорить поступающий перевод своей транзакцией (CPFP)
    Q_INVOKABLE void speedUpIncoming(const QString &coin, const QString &txid);
    // PSBT наблюдаемого кошелька: сохранить файлом, прочитать подписанный, отправить
    Q_INVOKABLE bool savePsbt(const QUrl &file);
    Q_INVOKABLE QString readSigned(const QUrl &file);
    Q_INVOKABLE void submitSigned(const QString &text);
    Q_INVOKABLE void loadApprovals(const QString &coin, int index);
    // свой контракт, разрешения которому проверять (on=false: забыть)
    Q_INVOKABLE void watchSpender(const QString &coin, const QString &address, bool on);
    Q_INVOKABLE void revokeApproval(const QString &coin, int index, const QString &token, const QString &spender);
    /// Пересчитать перевод по введённому: ответ ложится в sending.plan или sending.planError.
    Q_INVOKABLE void planSend(const QVariantMap &draft);
    /// Собрать перевод и отдать Keywarden на подпись; он покажет своё окно подтверждения.
    Q_INVOKABLE void submitSend(const QVariantMap &draft);
    /// PIN или мастер-пароль, когда Keywarden просит подтвердить трату.
    Q_INVOKABLE void authSend(const QString &secret);
    /// Заморозить монету или вернуть её в оборот.
    Q_INVOKABLE void toggleFrozen(const QString &id);
    Q_INVOKABLE void closeSend();
    /// Операции сети; `again`: спросить заново, даже если уже получены.
    Q_INVOKABLE void requestActivity(const QString &coin, bool again = false);
    /// Свой токен по адресу контракта; название сеть сообщает сама.
    Q_INVOKABLE void addToken(const QString &coin, const QString &contract);
    Q_INVOKABLE void removeToken(const QString &coin, const QString &contract);
    /// Метка своего адреса; пустая убирает её.
    Q_INVOKABLE void setLabel(const QString &coin, const QString &address, const QString &label);

    /// Применить событие службы к списку сетей; открыто для тестов.
    void applyNetwork(const QJsonObject &event);
    void setCoins(const QJsonArray &coins);

signals:
    void changed();
    void networksChanged();
    void sendingChanged();
    void settingsChanged();
    void stakingChanged();
    void approvalsChanged();
    void swappingChanged();
    void serversPinged(const QString &coin, const QVariantList &servers);
    /// Действие из настроек выполнено: короткий текст для показа.
    void done(const QString &text);
    void qrReady(const QString &text, int size, const QString &cells);
    void seedReady(const QVariantMap &result);
    void generated(const QString &phrase);
    void seedChecked(const QString &text, const QVariantMap &result);
    /// Кошелёк сохранён и открыт.
    void created();
    /// Сохранить кошелёк не удалось: текст для экрана создания.
    void createFailed(const QString &text);
    /// Служба отказала в действии: текст для показа.
    void problem(const QString &text);

private:
    using Reply = std::function<void(const QJsonObject &)>;
    void start();
    void call(QJsonObject request, Reply reply);
    void readOutput();
    void applyState(const QJsonObject &state);
    /// Запрос, у которого важна только ошибка: её увидит человек.
    void act(const QJsonObject &request);
    /// Запрос, на который служба отвечает настройками целиком.
    void applySettings(const QJsonObject &request);
    QJsonObject draftRequest(const char *cmd, const QVariantMap &draft) const;
    void finishSend(const QJsonObject &reply, int serial);
    void contactCall(QJsonObject request);

    QProcess process_;
    QByteArray pending_;
    QHash<int, Reply> waiting_;
    int nextId_ = 1;
    QString failure_, walletId_, fiat_;
    // службу запустить не удалось: до перезапуска окна больше не пробуем
    bool missing_ = false;
    // какой кошелёк служба уже открыла: выбранный после создания открывается следом
    QString opened_;
    // номер текущей операции отправки: старые ответы отбрасываются
    int sendSerial_ = 0;
    QVariantList wallets_, networks_;
    QVariantMap tor_, sending_, settings_, staking_, swapping_, approvals_;
    int quoteSerial_ = 0;
    bool showEmpty_ = false;
    // растёт с каждым пересчётом: ответ на прежний ввод не затирает ответ на новый
    int planSerial_ = 0;
    bool testnet_ = false;
};
