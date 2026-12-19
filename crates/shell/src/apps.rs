//! Built-in app state and models.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use glass_render::icons::AppIcon;

use crate::calc;
use crate::settings::SettingsPage;

/// Built-in applications available from the Dock, Launcher, and desktop.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AppKind {
    Files,
    Terminal,
    Notes,
    Calculator,
    Settings,
    Gallery,
}

impl AppKind {
    pub const ALL: [AppKind; 6] = [
        AppKind::Files,
        AppKind::Terminal,
        AppKind::Notes,
        AppKind::Calculator,
        AppKind::Settings,
        AppKind::Gallery,
    ];

    pub fn name(self) -> &'static str {
        match self {
            AppKind::Files => "Files",
            AppKind::Terminal => "Terminal",
            AppKind::Notes => "Notes",
            AppKind::Calculator => "Calculator",
            AppKind::Settings => "System Settings",
            AppKind::Gallery => "Wallpaper Gallery",
        }
    }

    pub fn short_name(self) -> &'static str {
        match self {
            AppKind::Files => "Files",
            AppKind::Terminal => "Terminal",
            AppKind::Notes => "Notes",
            AppKind::Calculator => "Calculator",
            AppKind::Settings => "Settings",
            AppKind::Gallery => "Gallery",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            AppKind::Files => "files",
            AppKind::Terminal => "terminal",
            AppKind::Notes => "notes",
            AppKind::Calculator => "calculator",
            AppKind::Settings => "settings",
            AppKind::Gallery => "gallery",
        }
    }

    pub fn icon(self) -> AppIcon {
        match self {
            AppKind::Files => AppIcon::Files,
            AppKind::Terminal => AppIcon::Terminal,
            AppKind::Notes => AppIcon::Notes,
            AppKind::Calculator => AppIcon::Calculator,
            AppKind::Settings => AppIcon::Settings,
            AppKind::Gallery => AppIcon::Gallery,
        }
    }

    pub fn dock_index(self) -> usize {
        AppKind::ALL
            .iter()
            .position(|candidate| *candidate == self)
            .unwrap_or(0)
    }
}

/// Filter apps for the Launcher search field.
pub fn filter_apps(query: &str) -> Vec<AppKind> {
    let needle = query.trim().to_ascii_lowercase();
    AppKind::ALL
        .iter()
        .copied()
        .filter(|app| needle.is_empty() || app.name().to_ascii_lowercase().contains(&needle))
        .collect()
}

/// A directory row in Files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEntryItem {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
}

#[derive(Clone, Debug)]
pub struct FilesState {
    pub cwd: PathBuf,
    pub entries: Vec<FileEntryItem>,
    pub status: String,
    pub scroll: usize,
}

impl FilesState {
    pub fn new(cwd: impl Into<PathBuf>) -> Self {
        let mut state = Self {
            cwd: cwd.into(),
            entries: Vec::new(),
            status: String::new(),
            scroll: 0,
        };
        state.refresh();
        state
    }

    pub fn refresh(&mut self) {
        let entries = match crate::app_sandbox::list_dir(&self.cwd) {
            Ok(entries) => entries,
            Err(error) => {
                self.entries.clear();
                self.status = format!("Cannot read folder: {error}");
                return;
            }
        };
        let count = entries.len();
        self.entries = entries;
        self.scroll = self.scroll.min(count.saturating_sub(1));
        self.status = format!("{count} items");
    }

    pub fn open_path(&mut self, path: impl Into<PathBuf>) {
        self.cwd = path.into();
        self.scroll = 0;
        self.refresh();
    }

    pub fn go_up(&mut self) {
        if let Some(parent) = self.cwd.parent() {
            if parent != self.cwd {
                let parent = parent.to_path_buf();
                self.open_path(parent);
            }
        }
    }

    pub fn create_folder(&mut self) -> Result<String, String> {
        for index in 1..=99 {
            let name = if index == 1 {
                "New Folder".to_string()
            } else {
                format!("New Folder {index}")
            };
            let path = self.cwd.join(&name);
            if path.exists() {
                continue;
            }
            match crate::app_sandbox::mkdir(&path) {
                Ok(()) => {
                    self.refresh();
                    return Ok(name);
                }
                Err(error) => {
                    self.status = format!("Cannot create folder: {error}");
                    return Err(self.status.clone());
                }
            }
        }
        self.status = "Too many New Folder names".to_string();
        Err(self.status.clone())
    }

    /// Indices of entries that the Files list should show. Hidden names start
    /// with a dot and are skipped unless `show_hidden` is true.
    pub fn visible_entry_indices(&self, show_hidden: bool) -> Vec<usize> {
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| show_hidden || !entry.name.starts_with('.'))
            .map(|(index, _)| index)
            .collect()
    }

    pub fn entry_path(&self, index: usize) -> Option<PathBuf> {
        self.entries
            .get(index)
            .map(|entry| self.cwd.join(&entry.name))
    }
}

/// Parse the effective UID from `/proc/self/status` contents.
pub fn parse_effective_uid(status: &str) -> Option<u32> {
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("Uid:") {
            return rest.split_whitespace().nth(1)?.parse().ok();
        }
    }
    None
}

fn effective_uid() -> Option<u32> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    parse_effective_uid(&status)
}

/// Which execution path the terminal takes for the current effective UID:
/// direct shell as the non-root session user, or BusyBox `su` fallback.
pub fn terminal_exec_mode(uid: Option<u32>) -> &'static str {
    if uid.is_some_and(|uid| uid != 0) {
        "direct"
    } else {
        "su"
    }
}

#[derive(Clone, Debug)]
pub struct TerminalState {
    pub cwd: PathBuf,
    pub input: String,
    pub lines: Vec<String>,
    pub history: Vec<String>,
}

impl Default for TerminalState {
    fn default() -> Self {
        Self::new()
    }
}

impl TerminalState {
    pub fn new() -> Self {
        Self {
            cwd: PathBuf::from("/home/rusty"),
            input: String::new(),
            lines: vec![
                "RustyOS Terminal".to_string(),
                "Real BusyBox sh commands run as user rusty (not root).".to_string(),
                "Try: id, uname -a, ls, pwd, cat README.txt".to_string(),
                String::new(),
            ],
            history: Vec::new(),
        }
    }

    pub fn prompt_short(cwd: &Path) -> String {
        let text = cwd.to_string_lossy();
        if text == "/home/rusty" {
            "~".to_string()
        } else if let Some(rest) = text.strip_prefix("/home/rusty/") {
            format!("~/{rest}")
        } else {
            text.to_string()
        }
    }

    pub fn prompt(&self) -> String {
        format!("rusty@rustyos:{} $ ", Self::prompt_short(&self.cwd))
    }

    fn push_line(&mut self, line: String) {
        for piece in line.split('\n') {
            self.lines.push(piece.trim_end_matches('\r').to_string());
        }
        if self.lines.len() > 350 {
            let extra = self.lines.len() - 300;
            self.lines.drain(0..extra);
        }
    }

    /// Execute the current input line. Returns the command and exit code for
    /// the session log, or `None` for an empty line.
    pub fn submit_input(&mut self) -> Option<(String, Option<i32>)> {
        let command = self.input.trim().to_string();
        self.input.clear();
        if command.is_empty() {
            return None;
        }
        self.history.push(command.clone());
        self.push_line(format!("{}{}", self.prompt(), command));

        if command == "clear" {
            self.lines.clear();
            return Some((command, Some(0)));
        }
        if command == "exit" {
            self.push_line("Use the RustyOS menu to shut down or restart.".to_string());
            return Some((command, Some(0)));
        }
        if command == "cd" || command.starts_with("cd ") {
            let argument = command.strip_prefix("cd").unwrap_or("").trim();
            let target = if argument.is_empty() || argument == "~" {
                PathBuf::from("/home/rusty")
            } else if let Some(rest) = argument.strip_prefix("~/") {
                PathBuf::from("/home/rusty").join(rest)
            } else {
                let candidate = PathBuf::from(argument);
                if candidate.is_absolute() {
                    candidate
                } else {
                    self.cwd.join(candidate)
                }
            };
            if target.is_dir() {
                self.cwd = target;
                return Some((command, Some(0)));
            }
            self.push_line(format!("cd: {}: No such directory", argument));
            return Some((command, Some(1)));
        }

        let mut used_app_helper = false;
        let mut shell = if Path::new("/bin/busybox").exists() {
            let mut command_builder = Command::new("/bin/busybox");
            if Path::new("/etc/rustyos-release").exists() {
                // The desktop normally runs as non-root user rusty. Only use
                // BusyBox su when launched from a privileged compatibility
                // shell; otherwise keep running directly as the session user.
                let mode = terminal_exec_mode(effective_uid());
                eprintln!("RUSTYOS_TERMINAL_EXEC user=rusty mode={mode}");
                if mode == "direct" {
                    if Path::new("/init").exists() {
                        // Add the stricter per-app Landlock layer for Terminal.
                        let _ = fs::remove_file("/tmp/rustyos-app-sandbox.status");
                        used_app_helper = true;
                        let mut helper = Command::new("/init");
                        helper.args([
                            "--app-sandbox",
                            "terminal",
                            "/bin/busybox",
                            "sh",
                            "-c",
                            &command,
                        ]);
                        helper
                    } else {
                        command_builder.args(["sh", "-c", &command]);
                        command_builder
                    }
                } else {
                    command_builder.args(["su", "-s", "/bin/sh", "rusty", "-c", &command]);
                    command_builder
                }
            } else {
                command_builder.args(["sh", "-c", &command]);
                command_builder
            }
        } else {
            // Host tests and previews use the host's POSIX sh; the Linux ISO
            // always has /bin/busybox.
            let mut command_builder = Command::new("sh");
            command_builder.args(["-c", &command]);
            command_builder
        };
        let output = shell
            .current_dir(&self.cwd)
            .env("PATH", "/bin:/sbin:/usr/bin:/usr/sbin")
            .env("HOME", "/home/rusty")
            .env("TERM", "linux")
            .output();
        if used_app_helper {
            match fs::read_to_string("/tmp/rustyos-app-sandbox.status") {
                Ok(status) if !status.trim().is_empty() => {
                    eprintln!("RUSTYOS_APP_SANDBOX {}", status.trim());
                }
                _ => eprintln!("RUSTYOS_APP_SANDBOX error=missing-status"),
            }
        }
        match output {
            Ok(result) => {
                let code = result.status.code();
                let mut text = String::from_utf8_lossy(&result.stdout).into_owned();
                let stderr = String::from_utf8_lossy(&result.stderr).into_owned();
                if !stderr.is_empty() {
                    if !text.is_empty() && !text.ends_with('\n') {
                        text.push('\n');
                    }
                    text.push_str(&stderr);
                }
                if !text.is_empty() {
                    self.push_line(text.trim_end_matches('\n').to_string());
                }
                Some((command, code))
            }
            Err(error) => {
                self.push_line(format!("terminal error: {error}"));
                Some((command, None))
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct NotesState {
    pub path: Option<PathBuf>,
    pub chars: Vec<char>,
    pub cursor: usize,
    pub status: String,
    default_path: PathBuf,
}

impl Default for NotesState {
    fn default() -> Self {
        Self::new_empty()
    }
}

impl NotesState {
    pub fn new_empty() -> Self {
        Self::new_empty_at(PathBuf::from("/home/rusty/Documents/Untitled.txt"))
    }

    pub fn new_empty_at(default_path: PathBuf) -> Self {
        Self {
            path: None,
            chars: Vec::new(),
            cursor: 0,
            status: "New note".to_string(),
            default_path,
        }
    }

    pub fn from_file(path: PathBuf, text: String) -> Self {
        let chars: Vec<char> = text.chars().collect();
        let cursor = chars.len();
        Self {
            default_path: path.clone(),
            path: Some(path),
            chars,
            cursor,
            status: "Opened".to_string(),
        }
    }

    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }

    pub fn file_label(&self) -> String {
        self.path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| "Untitled".to_string())
    }

    pub fn insert_char(&mut self, ch: char) {
        let at = self.cursor.min(self.chars.len());
        self.chars.insert(at, ch);
        self.cursor = at + 1;
        self.status = "Edited".to_string();
    }

    pub fn insert_tab(&mut self) {
        self.insert_char(' ');
        self.insert_char(' ');
    }

    pub fn backspace(&mut self) -> bool {
        if self.cursor == 0 || self.chars.is_empty() {
            return false;
        }
        let index = (self.cursor - 1).min(self.chars.len() - 1);
        self.chars.remove(index);
        self.cursor = index;
        self.status = "Edited".to_string();
        true
    }

    pub fn delete(&mut self) -> bool {
        if self.cursor >= self.chars.len() {
            return false;
        }
        self.chars.remove(self.cursor);
        self.status = "Edited".to_string();
        true
    }

    pub fn move_left(&mut self) {
        self.cursor = self.cursor.saturating_sub(1);
    }

    pub fn move_right(&mut self) {
        self.cursor = (self.cursor + 1).min(self.chars.len());
    }

    pub fn move_home(&mut self) {
        let mut index = self.cursor.min(self.chars.len());
        while index > 0 && self.chars[index - 1] != '\n' {
            index -= 1;
        }
        self.cursor = index;
    }

    pub fn move_end(&mut self) {
        let mut index = self.cursor.min(self.chars.len());
        while index < self.chars.len() && self.chars[index] != '\n' {
            index += 1;
        }
        self.cursor = index;
    }

    pub fn save(&mut self) -> Result<PathBuf, String> {
        let path = self
            .path
            .clone()
            .unwrap_or_else(|| self.default_path.clone());
        crate::app_sandbox::write_text("notes", &path, &self.text())
            .map_err(|e| format!("cannot save {}: {e}", path.display()))?;
        self.path = Some(path.clone());
        self.status = "Saved".to_string();
        Ok(path)
    }
}

/// State of the Calculator app.
#[derive(Clone, Debug, Default)]
pub struct CalculatorState {
    pub expr: String,
    pub result: Option<String>,
    pub evaluated: Option<String>,
    pub error: Option<String>,
    pub fresh: bool,
}

impl CalculatorState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn display(&self) -> String {
        if self.error.is_some() {
            return "Error".to_string();
        }
        if self.fresh {
            return self.result.clone().unwrap_or_else(|| {
                if self.expr.is_empty() {
                    "0".into()
                } else {
                    self.expr.clone()
                }
            });
        }
        if self.expr.is_empty() {
            "0".to_string()
        } else {
            self.expr.clone()
        }
    }

    pub fn secondary(&self) -> String {
        if let Some(error) = &self.error {
            return error.clone();
        }
        if self.fresh {
            return self.evaluated.clone().unwrap_or_default();
        }
        String::new()
    }

    fn append_token(&mut self, token: char) -> bool {
        let is_operator = matches!(token, '+' | '-' | '*' | '/' | '%' | ')');
        if self.fresh {
            if is_operator {
                if let Some(result) = &self.result {
                    self.expr = result.clone();
                }
            } else {
                self.expr.clear();
            }
            self.fresh = false;
            self.result = None;
            self.error = None;
        }
        self.expr.push(token);
        if let Some(error) = &self.error {
            if !is_operator {
                self.error = None;
            } else {
                let _ = error;
            }
        }
        true
    }

    fn evaluate_now(&mut self) -> bool {
        if self.expr.is_empty() {
            return false;
        }
        match calc::evaluate(&self.expr) {
            Ok(value) => {
                let formatted = calc::format_result(value);
                self.evaluated = Some(self.expr.clone());
                self.expr = formatted.clone();
                self.result = Some(formatted);
                self.error = None;
                self.fresh = true;
                true
            }
            Err(message) => {
                self.evaluated = Some(self.expr.clone());
                self.error = Some(message);
                self.result = None;
                self.fresh = false;
                true
            }
        }
    }

    /// Press one calculator button label or type a character.
    pub fn press(&mut self, label: &str) -> bool {
        match label {
            "AC" => {
                *self = Self::new();
                true
            }
            "DEL" => {
                if self.fresh {
                    self.fresh = false;
                    self.result = None;
                    self.error = None;
                    return true;
                }
                if self.expr.pop().is_some() {
                    self.error = None;
                    true
                } else {
                    false
                }
            }
            "=" => self.evaluate_now(),
            "+/-" => {
                if self.fresh {
                    self.fresh = false;
                    self.result = None;
                }
                if self.expr.starts_with('-') {
                    self.expr.remove(0);
                } else {
                    self.expr.insert(0, '-');
                }
                self.error = None;
                true
            }
            other => {
                let mut chars = other.chars();
                let Some(ch) = chars.next() else {
                    return false;
                };
                if chars.next().is_some() {
                    return false;
                }
                if !(ch.is_ascii_digit()
                    || matches!(ch, '.' | '+' | '-' | '*' | '/' | '(' | ')' | '%'))
                {
                    return false;
                }
                self.append_token(ch)
            }
        }
    }
}

/// Transient state of the System Settings app (the selected page).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettingsState {
    pub page: SettingsPage,
}

impl Default for SettingsState {
    fn default() -> Self {
        Self {
            page: SettingsPage::Appearance,
        }
    }
}

/// One window's app state.
#[derive(Clone, Debug)]
pub enum AppState {
    Files(FilesState),
    Terminal(TerminalState),
    Notes(NotesState),
    Calculator(CalculatorState),
    Settings(SettingsState),
    Gallery,
}

impl AppState {
    pub fn kind(&self) -> AppKind {
        match self {
            AppState::Files(_) => AppKind::Files,
            AppState::Terminal(_) => AppKind::Terminal,
            AppState::Notes(_) => AppKind::Notes,
            AppState::Calculator(_) => AppKind::Calculator,
            AppState::Settings(_) => AppKind::Settings,
            AppState::Gallery => AppKind::Gallery,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effective_uid_parser_reads_proc_status() {
        assert_eq!(
            parse_effective_uid("Name:\tinit\nUid:\t1000\t1000\t1000\t1000\n"),
            Some(1000)
        );
        assert_eq!(
            parse_effective_uid("Name:\tinit\nUid:\t0\t0\t0\t0\n"),
            Some(0)
        );
        assert_eq!(
            parse_effective_uid("Name:\tinit\nUid:\t0\t1000\t1000\t1000\n"),
            Some(1000)
        );
        assert_eq!(parse_effective_uid("Name:\tinit\n"), None);
        assert_eq!(parse_effective_uid("Uid:\t0\tbad\t0\t0\n"), None);
        assert_eq!(terminal_exec_mode(Some(1000)), "direct");
        assert_eq!(terminal_exec_mode(Some(0)), "su");
        assert_eq!(terminal_exec_mode(None), "su");
    }

    #[test]
    fn launcher_filter_matches_app_names() {
        assert_eq!(filter_apps("").len(), AppKind::ALL.len());
        assert_eq!(filter_apps("calc"), vec![AppKind::Calculator]);
        assert_eq!(filter_apps("SETTINGS"), vec![AppKind::Settings]);
        assert!(filter_apps("zzzz").is_empty());
    }

    #[test]
    fn calculator_state_evaluates_and_handles_fresh_results() {
        let mut c = CalculatorState::new();
        for ch in "6*7".chars() {
            c.press(&ch.to_string());
        }
        assert_eq!(c.display(), "6*7");
        c.press("=");
        assert_eq!(c.display(), "42");
        assert_eq!(c.secondary(), "6*7");
        c.press("+");
        c.press("8");
        c.press("=");
        assert_eq!(c.display(), "50");
        c.press("AC");
        assert_eq!(c.display(), "0");
        c.press("1");
        c.press("/");
        c.press("0");
        c.press("=");
        assert_eq!(c.display(), "Error");
        assert_eq!(c.secondary(), "Cannot divide by zero");
    }

    #[test]
    fn notes_editing_moves_cursor_and_saves_text() {
        let mut n = NotesState::new_empty();
        for ch in "hello".chars() {
            n.insert_char(ch);
        }
        n.backspace();
        n.insert_char('!');
        n.move_home();
        n.insert_char('>');
        assert_eq!(n.text(), ">hell!");
        n.move_end();
        n.delete();
        assert_eq!(n.text(), ">hell!");
        n.backspace();
        assert_eq!(n.text(), ">hell");
        n.move_home();
        n.delete();
        assert_eq!(n.text(), "hell");
        assert_eq!(n.file_label(), "Untitled");
    }
}
