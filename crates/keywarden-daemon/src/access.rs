//! Доступ программ к секретам через связку ключей и сокет службы: кому выдано «всегда»
//! и журнал последних обращений. Всё в памяти: после блокировки «всегда» пропадает,
//! после перезапуска службы пропадает и журнал.

use keywarden_core::ipc::AccessRecord;
use std::collections::VecDeque;
use std::sync::Mutex;

/// Больше строк журнал не держит: старые вытесняются.
const KEPT: usize = 200;

/// Кто на том конце сокета: программа и, для скриптов и посредников, её командная строка.
pub fn who(pid: Option<u32>) -> (String, Option<String>) {
    #[cfg(target_os = "linux")]
    if let Some(pid) = pid {
        let client = crate::requester::describe(pid);
        if !client.exe.is_empty() {
            return (client.exe, client.command);
        }
        // путь закрыт (процесс защищён от чтения): показываем имя с его слов и PID
        if let Some(name) = crate::requester::self_name(pid) {
            return (format!("{name} (PID {pid})"), None);
        }
    }
    match pid {
        Some(pid) => (format!("PID {pid}"), None),
        None => (
            keywarden_core::tr!("Неизвестная программа").to_string(),
            None,
        ),
    }
}

#[derive(Default)]
pub struct Access {
    /// (номер разблокировки, ключ доверия из `requester`)
    trusted: Mutex<Vec<(u64, String)>>,
    journal: Mutex<VecDeque<AccessRecord>>,
}

impl Access {
    // «всегда» выдаёт только связка ключей, а она есть только в Linux
    #[cfg(any(target_os = "linux", test))]
    pub fn is_trusted(&self, epoch: u64, key: &str) -> bool {
        self.trusted
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|(e, k)| *e == epoch && k == key)
    }

    // «всегда» выдаёт только связка ключей, а она есть только в Linux
    #[cfg(any(target_os = "linux", test))]
    pub fn trust(&self, epoch: u64, key: String) {
        let mut trusted = self.trusted.lock().unwrap_or_else(|e| e.into_inner());
        if !trusted.iter().any(|(e, k)| *e == epoch && *k == key) {
            trusted.push((epoch, key));
        }
    }

    /// Отозвать «всегда» у программы; `None`: у всех (база заблокирована).
    pub fn revoke(&self, key: Option<&str>) {
        let mut trusted = self.trusted.lock().unwrap_or_else(|e| e.into_inner());
        match key {
            Some(key) => trusted.retain(|(_, k)| k != key),
            None => trusted.clear(),
        }
    }

    /// Ключи доверия текущей разблокировки: программа и, через перевод строки, её скрипт.
    pub fn trusted(&self, epoch: u64) -> Vec<String> {
        self.trusted
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|(e, _)| *e == epoch)
            .map(|(_, key)| key.clone())
            .collect()
    }

    pub fn record(&self, program: &str, what: &str, outcome: &str) {
        let mut journal = self.journal.lock().unwrap_or_else(|e| e.into_inner());
        if journal.len() == KEPT {
            journal.pop_back();
        }
        journal.push_front(AccessRecord {
            when: chrono::Local::now().format("%H:%M").to_string(),
            program: program.to_string(),
            what: what.to_string(),
            outcome: outcome.to_string(),
        });
    }

    /// Журнал, свежие записи первыми.
    pub fn journal(&self) -> Vec<AccessRecord> {
        self.journal
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trust_is_per_unlock_and_can_be_revoked() {
        let access = Access::default();
        access.trust(1, "/usr/bin/git".into());
        access.trust(1, "/usr/bin/git".into());
        access.trust(1, "/usr/bin/python3\n/home/u/a.py".into());
        assert!(access.is_trusted(1, "/usr/bin/git"));
        // после блокировки и новой разблокировки номер другой: прежнее «всегда» не действует
        assert!(!access.is_trusted(2, "/usr/bin/git"));
        assert_eq!(access.trusted(1).len(), 2);
        access.revoke(Some("/usr/bin/git"));
        assert!(!access.is_trusted(1, "/usr/bin/git"));
        assert_eq!(
            access.trusted(1),
            vec!["/usr/bin/python3\n/home/u/a.py".to_string()]
        );
        access.revoke(None);
        assert!(access.trusted(1).is_empty());
    }

    #[test]
    fn journal_keeps_the_latest_records() {
        let access = Access::default();
        for i in 0..KEPT + 5 {
            access.record("/usr/bin/git", &format!("запись {i}"), "allowed");
        }
        let journal = access.journal();
        assert_eq!(journal.len(), KEPT);
        assert_eq!(journal[0].what, format!("запись {}", KEPT + 4));
        assert_eq!(journal[0].outcome, "allowed");
    }
}
