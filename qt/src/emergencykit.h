#pragma once

#include <QString>

// Аварийный лист: что нужно, чтобы открыть базу без этого компьютера. Мастер-пароль и
// сид-фразы на листе не печатаются: для них пустые поля, их вписывают от руки.
struct EmergencyKit {
    QString database;
    QString keyfile;
    QString yubikey;
    QString webdav;
    QString profile;
};

// PDF на A4. Ответ: пустая строка или текст ошибки.
QString writeEmergencyKit(const QString &file, const EmergencyKit &kit);
