//! Кто просит секрет у связки ключей: программа, её командная строка, скрипт и причина.
//! Всё читается из /proc просящего. Процесс того же пользователя может подделать эти сведения,
//! поэтому они только подсказка владельцу в окне, а не защита от вредной программы.

use std::path::{Path, PathBuf};

/// Больше знаков командной строки или причины в окне не показываем.
const SHOWN: usize = 300;

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Requester {
    /// путь к программе; пусто, если узнать не удалось
    pub exe: String,
    /// командная строка, когда программа сама ничего не говорит (интерпретатор, посредник)
    pub command: Option<String>,
    /// кто запустил посредника: (программа, командная строка)
    pub parent: Option<(String, String)>,
    /// причина со слов программы (KEYWARDEN_REASON)
    pub reason: Option<String>,
    /// ключ для «разрешить всегда»; None: бессрочное разрешение выдать некому
    pub trust: Option<String>,
}

/// Процесс, как его видно в /proc.
#[derive(Debug, Default, Clone)]
pub struct Process {
    pub exe: String,
    pub argv: Vec<String>,
    pub cwd: PathBuf,
}

#[derive(Debug, PartialEq)]
enum Kind {
    Plain,
    Interpreter,
    /// читает секрет не для себя, а для того, кто её запустил (secret-tool, busctl, env)
    Broker,
}

/// Имя программы без пути и номера версии: `/usr/bin/python3.12` это `python`.
fn family(exe: &str) -> &str {
    let name = exe.rsplit('/').next().unwrap_or(exe);
    name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.')
}

fn kind(exe: &str) -> Kind {
    match family(exe) {
        "python" | "bash" | "sh" | "zsh" | "dash" | "fish" | "node" | "nodejs" | "perl"
        | "ruby" => Kind::Interpreter,
        // утилиты D-Bus тоже читают секрет для того, кто их запустил
        "env" | "secret-tool" | "busctl" | "gdbus" | "dbus-send" | "qdbus" => Kind::Broker,
        _ => Kind::Plain,
    }
}

/// Текст для окна: одна строка без управляющих и разворачивающих знаков, не длиннее 300.
pub fn clean(text: &str) -> String {
    let flat: String = text
        .chars()
        .map(|c| {
            // знаки смены направления письма меняют порядок букв на экране
            let bidi = matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
            if c.is_control() || bidi { ' ' } else { c }
        })
        .collect();
    let flat = flat.trim();
    if flat.chars().count() <= SHOWN {
        return flat.to_string();
    }
    flat.chars().take(SHOWN).chain(['…']).collect()
}

/// Путь к скрипту из командной строки интерпретатора. None: код пришёл не из файла
/// (`-c`, `-m`, stdin) или разобрать строку надёжно нельзя.
pub fn script(argv: &[String], cwd: &Path) -> Option<PathBuf> {
    let (program, rest) = argv.split_first()?;
    let name = family(program);
    let mut args = rest.iter().map(String::as_str);
    if name == "env" {
        return env_command(rest).and_then(|command| script(command, cwd));
    }
    // параметры, после которых идёт код, а не файл
    let inline: &[char] = match name {
        "python" => &['c', 'm'],
        "perl" => &['e', 'E'],
        "ruby" => &['e'],
        "node" | "nodejs" => &['e', 'p'],
        // -s: команды читаются из stdin
        _ => &['c', 's'],
    };
    // параметры со значением в следующем слове
    let valued: &[char] = match name {
        "python" => &['W', 'X'],
        "node" | "nodejs" => &['r'],
        "perl" | "ruby" => &[],
        _ => &['o', 'O'],
    };
    while let Some(arg) = args.next() {
        if arg == "--" {
            return args.next().map(|file| absolute(file, cwd));
        }
        if arg == "-" {
            return None;
        }
        if let Some(long) = arg.strip_prefix("--") {
            // у длинного параметра без "=" не понять, забирает ли он следующее слово
            if !long.contains('=') {
                return None;
            }
        } else if let Some(flags) = arg.strip_prefix('-') {
            if flags.contains(inline) {
                return None;
            }
            if flags.ends_with(valued) {
                args.next();
            }
        } else {
            return Some(absolute(arg, cwd));
        }
    }
    None
}

/// Команда, которую запускает `env`: без его параметров и присваиваний.
fn env_command(args: &[String]) -> Option<&[String]> {
    let mut i = 0;
    while let Some(arg) = args.get(i) {
        match arg.as_str() {
            "-u" | "--unset" | "-C" | "--chdir" => i += 2,
            // -S делит строку на слова по своим правилам
            a if a.starts_with("-S") || a.starts_with("--split-string") => return None,
            a if a.starts_with('-') || a.contains('=') => i += 1,
            _ => return Some(&args[i..]),
        }
    }
    None
}

fn absolute(file: &str, cwd: &Path) -> PathBuf {
    cwd.join(file)
}

/// Ключ доверия для «всегда»: программа, а у интерпретатора ещё и скрипт.
fn trust(process: &Process, parent: Option<&Process>) -> Option<String> {
    match kind(&process.exe) {
        Kind::Plain if process.exe.is_empty() => None,
        Kind::Plain => Some(process.exe.clone()),
        Kind::Interpreter => {
            let file = script(&process.argv, &process.cwd)?;
            // настоящий путь: одна и та же ссылка не должна вести на разные файлы
            let file = std::fs::canonicalize(&file).unwrap_or(file);
            Some(format!("{}\n{}", process.exe, file.display()))
        }
        Kind::Broker => {
            let parent = parent?;
            // посредник за посредником: кому достанется секрет, уже не проследить
            if kind(&parent.exe) == Kind::Broker {
                return None;
            }
            Some(format!("{}\n{}", process.exe, trust(parent, None)?))
        }
    }
}

/// Что показать в окне и чему доверять, по данным процесса и его родителя.
pub fn identify(process: &Process, parent: Option<&Process>) -> Requester {
    let role = kind(&process.exe);
    Requester {
        exe: process.exe.clone(),
        command: (role != Kind::Plain).then(|| clean(&process.argv.join(" "))),
        parent: parent
            .filter(|_| role == Kind::Broker)
            .map(|p| (p.exe.clone(), clean(&p.argv.join(" ")))),
        reason: None,
        trust: trust(process, parent),
    }
}

fn read(pid: u32) -> Process {
    let argv = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    Process {
        exe: std::fs::read_link(format!("/proc/{pid}/exe"))
            .map(|p| p.display().to_string())
            .unwrap_or_default(),
        argv: argv
            .split(|b| *b == 0)
            .filter(|word| !word.is_empty())
            .map(|word| String::from_utf8_lossy(word).into_owned())
            .collect(),
        cwd: std::fs::read_link(format!("/proc/{pid}/cwd")).unwrap_or_default(),
    }
}

/// Имя, которым процесс назвал себя сам (первое слово командной строки). Нужно, когда путь
/// к программе прочитать нельзя: окна Keywarden запрещают читать свою память и /proc/<pid>/exe.
pub fn self_name(pid: u32) -> Option<String> {
    read(pid).argv.into_iter().next().map(|name| clean(&name))
}

fn parent_pid(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // имя процесса в скобках может содержать пробелы; после него состояние и PID родителя
    stat.rsplit_once(") ")?.1.split(' ').nth(1)?.parse().ok()
}

fn reason(pid: u32) -> Option<String> {
    let environ = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
    let value = environ
        .split(|b| *b == 0)
        .find_map(|var| var.strip_prefix(b"KEYWARDEN_REASON="))?;
    Some(clean(&String::from_utf8_lossy(value))).filter(|r| !r.is_empty())
}

/// Сведения о процессе с данным PID.
pub fn describe(pid: u32) -> Requester {
    let process = read(pid);
    let parent = parent_pid(pid).map(read);
    Requester {
        reason: reason(pid),
        ..identify(&process, parent.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split(' ').map(str::to_string).collect()
    }

    fn found(line: &str) -> Option<String> {
        script(&words(line), Path::new("/work")).map(|p| p.display().to_string())
    }

    fn process(exe: &str, line: &str) -> Process {
        Process {
            exe: exe.into(),
            argv: words(line),
            cwd: "/work".into(),
        }
    }

    #[test]
    fn script_path_is_found() {
        assert_eq!(
            found("python3 /tmp/a.py --all").as_deref(),
            Some("/tmp/a.py")
        );
        assert_eq!(found("python3 a.py").as_deref(), Some("/work/a.py"));
        assert_eq!(
            found("/usr/bin/python3.12 -I -W ignore a.py").as_deref(),
            Some("/work/a.py")
        );
        assert_eq!(found("env python3 x.py").as_deref(), Some("/work/x.py"));
        assert_eq!(
            found("env -i A=1 -u B bash run.sh").as_deref(),
            Some("/work/run.sh")
        );
        assert_eq!(
            found("bash -eu -o pipefail /opt/run.sh").as_deref(),
            Some("/opt/run.sh")
        );
        assert_eq!(found("node -- app.js").as_deref(), Some("/work/app.js"));
        assert_eq!(found("perl -w tool.pl").as_deref(), Some("/work/tool.pl"));
    }

    #[test]
    fn inline_code_has_no_script() {
        assert_eq!(found("python3 -c print(1)"), None);
        assert_eq!(found("python3 -Ic print(1)"), None);
        assert_eq!(found("python3 -m mod"), None);
        assert_eq!(found("python3"), None);
        assert_eq!(found("python3 -"), None);
        assert_eq!(found("bash -c ls"), None);
        assert_eq!(found("sh -ec ls"), None);
        assert_eq!(found("bash -s arg"), None);
        assert_eq!(found("env bash -c ls"), None);
        assert_eq!(found("env -S python3 a.py"), None);
        assert_eq!(found("node -e 1"), None);
        assert_eq!(found("node --require hook.js app.js"), None);
        assert_eq!(found("perl -e 1"), None);
        assert_eq!(found("ruby -e 1"), None);
    }

    #[test]
    fn trust_key_includes_the_script() {
        let python = "/usr/bin/python3.12";
        let a = identify(&process(python, "python3 /tmp/a.py"), None);
        let b = identify(&process(python, "python3 /tmp/b.py"), None);
        assert!(a.trust.is_some());
        assert_ne!(a.trust, b.trust);
        assert_eq!(
            a.trust,
            identify(&process(python, "python3 /tmp/a.py -v"), None).trust
        );
        assert_eq!(
            identify(&process(python, "python3 -c pass"), None).trust,
            None
        );
        assert_eq!(a.command.as_deref(), Some("python3 /tmp/a.py"));
    }

    #[test]
    fn plain_program_is_trusted_by_path() {
        let firefox = identify(&process("/usr/lib/firefox/firefox", "firefox"), None);
        assert_eq!(firefox.trust.as_deref(), Some("/usr/lib/firefox/firefox"));
        assert_eq!(firefox.command, None);
        assert_eq!(firefox.parent, None);
        assert_eq!(identify(&Process::default(), None).trust, None);
    }

    #[test]
    fn broker_is_trusted_together_with_its_parent() {
        let tool = process("/usr/bin/secret-tool", "secret-tool lookup app x");
        let script_a = process("/usr/bin/bash", "bash /opt/a.sh");
        let script_b = process("/usr/bin/bash", "bash /opt/b.sh");
        let shell = process("/usr/bin/zsh", "zsh");
        let from_a = identify(&tool, Some(&script_a));
        assert_eq!(
            from_a.parent,
            Some(("/usr/bin/bash".into(), "bash /opt/a.sh".into()))
        );
        assert!(from_a.trust.is_some());
        assert_ne!(from_a.trust, identify(&tool, Some(&script_b)).trust);
        // из интерактивной оболочки и без родителя запомнить некого
        assert_eq!(identify(&tool, Some(&shell)).trust, None);
        assert_eq!(identify(&tool, None).trust, None);
        assert_eq!(identify(&tool, Some(&tool)).trust, None);
    }

    #[test]
    fn text_for_the_window_is_cleaned_and_cut() {
        assert_eq!(clean("a\nb\tc\u{1b}[31m"), "a b c [31m");
        assert_eq!(clean("abc\u{202e}gpj.exe"), "abc gpj.exe");
        let long = clean(&"я".repeat(400));
        assert_eq!(long.chars().count(), SHOWN + 1);
        assert!(long.ends_with('…'));
        assert_eq!(clean(&"я".repeat(SHOWN)).chars().count(), SHOWN);
    }

    #[test]
    fn own_process_is_read_from_proc() {
        let me = describe(std::process::id());
        assert!(me.exe.starts_with('/'));
        assert_eq!(
            parent_pid(std::process::id()),
            Some(std::os::unix::process::parent_id())
        );
    }
}
