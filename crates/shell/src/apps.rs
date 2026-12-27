//! Built-in app state and models.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use glass_render::icons::AppIcon;

use crate::calc;
use crate::clock;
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
    Calendar,
    Activity,
    Installer,
    Reminders,
    Clock,
    Preview,
}

/// Number of built-in apps; Dock and Launcher sizes derive from this.
pub const APP_COUNT: usize = AppKind::ALL.len();

impl AppKind {
    pub const ALL: [AppKind; 12] = [
        AppKind::Files,
        AppKind::Terminal,
        AppKind::Notes,
        AppKind::Calculator,
        AppKind::Settings,
        AppKind::Gallery,
        AppKind::Calendar,
        AppKind::Activity,
        AppKind::Installer,
        AppKind::Reminders,
        AppKind::Clock,
        AppKind::Preview,
    ];

    pub fn name(self) -> &'static str {
        match self {
            AppKind::Files => "Files",
            AppKind::Terminal => "Terminal",
            AppKind::Notes => "Notes",
            AppKind::Calculator => "Calculator",
            AppKind::Settings => "System Settings",
            AppKind::Gallery => "Wallpaper Gallery",
            AppKind::Calendar => "Calendar",
            AppKind::Activity => "Activity Monitor",
            AppKind::Installer => "App Installer",
            AppKind::Reminders => "Reminders",
            AppKind::Clock => "Clock",
            AppKind::Preview => "Preview",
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
            AppKind::Calendar => "Calendar",
            AppKind::Activity => "Activity",
            AppKind::Installer => "Installer",
            AppKind::Reminders => "Reminders",
            AppKind::Clock => "Clock",
            AppKind::Preview => "Preview",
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
            AppKind::Calendar => "calendar",
            AppKind::Activity => "activity",
            AppKind::Installer => "installer",
            AppKind::Reminders => "reminders",
            AppKind::Clock => "clock",
            AppKind::Preview => "preview",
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
            AppKind::Calendar => AppIcon::Calendar,
            AppKind::Activity => AppIcon::Activity,
            AppKind::Installer => AppIcon::Installer,
            AppKind::Reminders => AppIcon::Reminders,
            AppKind::Clock => AppIcon::Clock,
            AppKind::Preview => AppIcon::Preview,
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

/// One mixed result in the Launcher search list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LauncherResult {
    App(AppKind),
    Setting(SettingsPage),
    File(PathBuf),
    Reminder(String),
}

impl LauncherResult {
    pub fn title(&self) -> String {
        match self {
            LauncherResult::App(app) => app.name().to_string(),
            LauncherResult::Setting(page) => page.label().to_string(),
            LauncherResult::File(path) => path
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_else(|| path.display().to_string()),
            LauncherResult::Reminder(text) => text.clone(),
        }
    }

    pub fn subtitle(&self) -> String {
        match self {
            LauncherResult::App(_) => "Application".to_string(),
            LauncherResult::Setting(_) => "System Settings".to_string(),
            LauncherResult::File(path) => path
                .parent()
                .map(|parent| parent.display().to_string())
                .unwrap_or_default(),
            LauncherResult::Reminder(_) => "Reminders".to_string(),
        }
    }

    pub fn id(&self) -> &'static str {
        match self {
            LauncherResult::App(_) => "app",
            LauncherResult::Setting(_) => "setting",
            LauncherResult::File(_) => "file",
            LauncherResult::Reminder(_) => "reminder",
        }
    }
}

/// Settings pages whose names match a Launcher query.
pub fn filter_settings(query: &str) -> Vec<SettingsPage> {
    let needle = query.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }
    SettingsPage::ALL
        .iter()
        .copied()
        .filter(|page| page.label().to_ascii_lowercase().contains(&needle))
        .collect()
}

/// True when a path has an image extension that Preview can open.
pub fn is_preview_image_path(path: &Path) -> bool {
    path.extension().is_some_and(|ext| {
        matches!(
            ext.to_string_lossy().to_ascii_lowercase().as_str(),
            "png" | "jpg" | "jpeg" | "gif" | "webp"
        )
    })
}

/// A notification shown in the notification center.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopNotification {
    pub title: String,
    pub body: String,
    pub time: String,
}

/// A directory row in Files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEntryItem {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilesPromptAction {
    NewFile,
    Rename,
}

/// Inline name prompt shown in the Files footer for New File and Rename.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilesPrompt {
    pub action: FilesPromptAction,
    pub title: String,
    pub input: String,
    pub replace_on_type: bool,
}

#[derive(Clone, Debug)]
pub struct FilesState {
    pub cwd: PathBuf,
    pub entries: Vec<FileEntryItem>,
    pub status: String,
    pub scroll: usize,
    pub selected: Option<String>,
    pub prompt: Option<FilesPrompt>,
}

/// Reject empty, dot-only, and path-separator names before a file helper runs.
pub fn valid_entry_name(name: &str) -> Result<(), &'static str> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("Name cannot be empty");
    }
    if trimmed == "." || trimmed == ".." {
        return Err("Name cannot be . or ..");
    }
    if trimmed.contains('/') || trimmed.contains('\\') || trimmed.contains('\0') {
        return Err("Name cannot contain a path separator");
    }
    if name != trimmed {
        return Err("Name cannot start or end with spaces");
    }
    Ok(())
}

impl FilesState {
    pub fn new(cwd: impl Into<PathBuf>) -> Self {
        let mut state = Self {
            cwd: cwd.into(),
            entries: Vec::new(),
            status: String::new(),
            scroll: 0,
            selected: None,
            prompt: None,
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
        if let Some(selected) = &self.selected {
            if !self.entries.iter().any(|entry| &entry.name == selected) {
                self.selected = None;
            }
        }
        self.scroll = self.scroll.min(count.saturating_sub(1));
        self.status = format!("{count} items");
    }

    pub fn open_path(&mut self, path: impl Into<PathBuf>) {
        self.cwd = path.into();
        self.scroll = 0;
        self.selected = None;
        self.prompt = None;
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
                    self.selected = Some(name.clone());
                    self.refresh();
                    self.status = format!("Created {name}");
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

    pub fn begin_new_file(&mut self) {
        self.prompt = Some(FilesPrompt {
            action: FilesPromptAction::NewFile,
            title: "New file name".to_string(),
            input: "New File.txt".to_string(),
            replace_on_type: true,
        });
        self.status = "Type a file name and press Enter".to_string();
    }

    pub fn begin_rename(&mut self) -> Result<(), String> {
        let Some(name) = self.selected.clone() else {
            self.status = "Select a file or folder to rename".to_string();
            return Err(self.status.clone());
        };
        self.prompt = Some(FilesPrompt {
            action: FilesPromptAction::Rename,
            title: format!("Rename {name}"),
            input: name,
            replace_on_type: true,
        });
        self.status = "Type the new name and press Enter".to_string();
        Ok(())
    }

    pub fn cancel_prompt(&mut self) {
        if self.prompt.take().is_some() {
            self.status = format!("{} items", self.entries.len());
        }
    }

    pub fn prompt_push_char(&mut self, ch: char) {
        if let Some(prompt) = self.prompt.as_mut() {
            if prompt.replace_on_type {
                prompt.input.clear();
                prompt.replace_on_type = false;
            }
            if prompt.input.chars().count() < 96 && !ch.is_control() {
                prompt.input.push(ch);
            }
        }
    }

    pub fn prompt_backspace(&mut self) {
        if let Some(prompt) = self.prompt.as_mut() {
            prompt.replace_on_type = false;
            prompt.input.pop();
        }
    }

    /// Apply the active prompt. On error the prompt stays open so the user
    /// can correct the name.
    pub fn confirm_prompt(&mut self) -> Result<Option<String>, String> {
        let Some(prompt) = self.prompt.clone() else {
            return Ok(None);
        };
        let result = match prompt.action {
            FilesPromptAction::NewFile => self.create_file(&prompt.input),
            FilesPromptAction::Rename => {
                let Some(old) = self.selected.clone() else {
                    let error = "Nothing is selected".to_string();
                    self.status = error.clone();
                    return Err(error);
                };
                self.rename_entry(&old, &prompt.input)
            }
        };
        match result {
            Ok(name) => {
                self.prompt = None;
                Ok(Some(name))
            }
            Err(error) => {
                self.status = error.clone();
                Err(error)
            }
        }
    }

    pub fn create_file(&mut self, name: &str) -> Result<String, String> {
        valid_entry_name(name).map_err(|error| {
            let message = error.to_string();
            self.status = message.clone();
            message
        })?;
        let path = self.cwd.join(name);
        if path.exists() {
            let message = format!("{name} already exists");
            self.status = message.clone();
            return Err(message);
        }
        if let Err(error) = crate::app_sandbox::write_text("files", &path, "") {
            let message = format!("Cannot create file: {error}");
            self.status = message.clone();
            return Err(message);
        }
        self.refresh();
        self.selected = Some(name.to_string());
        self.status = format!("Created {name}");
        Ok(name.to_string())
    }

    pub fn rename_entry(&mut self, old_name: &str, new_name: &str) -> Result<String, String> {
        if old_name == new_name {
            self.status = format!("Name unchanged: {new_name}");
            return Ok(new_name.to_string());
        }
        valid_entry_name(new_name).map_err(|error| {
            let message = error.to_string();
            self.status = message.clone();
            message
        })?;
        let source = self.cwd.join(old_name);
        let target = self.cwd.join(new_name);
        if !source.exists() {
            let message = format!("{old_name} no longer exists");
            self.status = message.clone();
            return Err(message);
        }
        if target.exists() {
            let message = format!("{new_name} already exists");
            self.status = message.clone();
            return Err(message);
        }
        if let Err(error) = crate::app_sandbox::rename_path(&source, &target) {
            let message = format!("Cannot rename: {error}");
            self.status = message.clone();
            return Err(message);
        }
        self.refresh();
        self.selected = Some(new_name.to_string());
        self.status = format!("Renamed to {new_name}");
        Ok(new_name.to_string())
    }

    fn unique_trash_path(trash_root: &Path, name: &str) -> PathBuf {
        let direct = trash_root.join(name);
        if !direct.exists() {
            return direct;
        }
        let path = Path::new(name);
        let stem = path
            .file_stem()
            .map(|value| value.to_string_lossy().to_string())
            .unwrap_or_else(|| name.to_string());
        let extension = path
            .extension()
            .map(|value| value.to_string_lossy().to_string());
        for index in 2..=999 {
            let candidate_name = match &extension {
                Some(ext) => format!("{stem} {index}.{ext}"),
                None => format!("{stem} {index}"),
            };
            let candidate = trash_root.join(candidate_name);
            if !candidate.exists() {
                return candidate;
            }
        }
        trash_root.join(format!("{stem}-{}", std::process::id()))
    }

    /// Move the selected entry to the Trash folder under `home`.
    pub fn trash_selected(&mut self, home: &Path) -> Result<String, String> {
        let Some(name) = self.selected.clone() else {
            let message = "Select a file or folder to move to Trash".to_string();
            self.status = message.clone();
            return Err(message);
        };
        let trash_dir = home.join(".local/share/Trash");
        let trash_root = trash_dir.join("files");
        if self.cwd.starts_with(&trash_root) {
            let message = "This item is already in Trash".to_string();
            self.status = message.clone();
            return Err(message);
        }
        let source = self.cwd.join(&name);
        if self.cwd.starts_with(&trash_dir) || source.starts_with(&trash_dir) {
            let message = "This item is part of Trash".to_string();
            self.status = message.clone();
            return Err(message);
        }
        if !source.exists() {
            let message = format!("{name} no longer exists");
            self.status = message.clone();
            return Err(message);
        }
        if let Err(error) = crate::app_sandbox::mkdir(&trash_root) {
            let message = format!("Cannot open Trash: {error}");
            self.status = message.clone();
            return Err(message);
        }
        let destination = Self::unique_trash_path(&trash_root, &name);
        if let Err(error) = crate::app_sandbox::rename_path(&source, &destination) {
            let message = format!("Cannot move to Trash: {error}");
            self.status = message.clone();
            return Err(message);
        }
        self.selected = None;
        self.refresh();
        self.status = format!("Moved {name} to Trash");
        Ok(name)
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
    home: PathBuf,
    pub input: String,
    pub lines: Vec<String>,
    pub history: Vec<String>,
    history_pos: Option<usize>,
    draft_input: String,
}

impl Default for TerminalState {
    fn default() -> Self {
        Self::new()
    }
}

impl TerminalState {
    /// Terminal that starts in the guest home `/home/rusty`.
    pub fn new() -> Self {
        Self::new_at(PathBuf::from("/home/rusty"))
    }

    /// Terminal that starts in `home`. The desktop passes its own home so
    /// host previews and tests do not depend on a `/home/rusty` directory.
    pub fn new_at(home: PathBuf) -> Self {
        Self {
            cwd: home.clone(),
            home,
            input: String::new(),
            lines: vec![
                "RustyOS Terminal".to_string(),
                "Real BusyBox sh commands run as user rusty (not root).".to_string(),
                "Try: id, uname -a, ls, pwd, cat README.txt".to_string(),
                String::new(),
            ],
            history: Vec::new(),
            history_pos: None,
            draft_input: String::new(),
        }
    }

    /// Shorten a path under `home` to `~` or `~/...`.
    pub fn prompt_short(cwd: &Path, home: &Path) -> String {
        let text = cwd.to_string_lossy();
        let home_text = home.to_string_lossy();
        let home_trimmed = home_text.trim_end_matches(&['/', '\\'][..]);
        if home_trimmed.is_empty() {
            return text.to_string();
        }
        let Some(rest) = text.strip_prefix(home_trimmed) else {
            return text.to_string();
        };
        if rest.is_empty() {
            "~".to_string()
        } else if let Some(rest) = rest.strip_prefix(&['/', '\\'][..]) {
            format!("~/{rest}")
        } else {
            text.to_string()
        }
    }

    pub fn prompt(&self) -> String {
        format!(
            "rusty@rustyos:{} $ ",
            Self::prompt_short(&self.cwd, &self.home)
        )
    }

    /// Recall the previous command from history, saving the current draft.
    pub fn history_prev(&mut self) -> bool {
        if self.history.is_empty() {
            return false;
        }
        let next = match self.history_pos {
            None => {
                self.draft_input = self.input.clone();
                self.history.len() - 1
            }
            Some(0) => 0,
            Some(index) => index - 1,
        };
        self.history_pos = Some(next);
        self.input = self.history[next].clone();
        true
    }

    /// Move forward in history, restoring the unsent draft after the newest entry.
    pub fn history_next(&mut self) -> bool {
        let Some(index) = self.history_pos else {
            return false;
        };
        if index + 1 < self.history.len() {
            let next = index + 1;
            self.history_pos = Some(next);
            self.input = self.history[next].clone();
        } else {
            self.history_pos = None;
            self.input = self.draft_input.clone();
        }
        true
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
        self.history_pos = None;
        self.draft_input.clear();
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
                self.home.clone()
            } else if let Some(rest) = argument.strip_prefix("~/") {
                self.home.join(rest)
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
            .env("HOME", &self.home)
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
    pub select_all: bool,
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
            select_all: false,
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
            select_all: false,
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
        if self.select_all {
            self.chars.clear();
            self.cursor = 0;
            self.select_all = false;
        }
        let at = self.cursor.min(self.chars.len());
        self.chars.insert(at, ch);
        self.cursor = at + 1;
        self.status = "Edited".to_string();
    }

    pub fn insert_tab(&mut self) {
        self.insert_char(' ');
        self.insert_char(' ');
    }

    pub fn select_all_text(&mut self) {
        self.select_all = true;
        self.cursor = self.chars.len();
    }

    /// Copy the selected text. Notes currently supports Select All.
    pub fn copy_selection(&self) -> Option<String> {
        if self.select_all {
            Some(self.text())
        } else {
            None
        }
    }

    pub fn cut_selection(&mut self) -> Option<String> {
        if !self.select_all {
            return None;
        }
        let text = self.text();
        self.chars.clear();
        self.cursor = 0;
        self.select_all = false;
        self.status = "Edited".to_string();
        Some(text)
    }

    pub fn paste_text(&mut self, text: &str) {
        if self.select_all {
            self.chars.clear();
            self.cursor = 0;
            self.select_all = false;
        }
        let insert: Vec<char> = text.chars().collect();
        let at = self.cursor.min(self.chars.len());
        self.chars.splice(at..at, insert.iter().copied());
        self.cursor = at + insert.len();
        if !insert.is_empty() {
            self.status = "Edited".to_string();
        }
    }

    pub fn backspace(&mut self) -> bool {
        if self.select_all {
            if self.chars.is_empty() {
                self.select_all = false;
                return false;
            }
            self.chars.clear();
            self.cursor = 0;
            self.select_all = false;
            self.status = "Edited".to_string();
            return true;
        }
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
        if self.select_all {
            return self.backspace();
        }
        if self.cursor >= self.chars.len() {
            return false;
        }
        self.chars.remove(self.cursor);
        self.status = "Edited".to_string();
        true
    }

    pub fn move_left(&mut self) {
        self.select_all = false;
        self.cursor = self.cursor.saturating_sub(1);
    }

    pub fn move_right(&mut self) {
        self.select_all = false;
        self.cursor = (self.cursor + 1).min(self.chars.len());
    }

    pub fn move_home(&mut self) {
        self.select_all = false;
        let mut index = self.cursor.min(self.chars.len());
        while index > 0 && self.chars[index - 1] != '\n' {
            index -= 1;
        }
        self.cursor = index;
    }

    pub fn move_end(&mut self) {
        self.select_all = false;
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

pub const REMINDERS_RELATIVE_PATH: &str = ".config/rustyos/reminders.txt";
pub const REMINDERS_MAX_ITEMS: usize = 200;
pub const REMINDERS_MAX_CHARS: usize = 120;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReminderItem {
    pub text: String,
    pub done: bool,
}

/// State of the Reminders app. Tasks are saved as `[ ]`/`[x]` lines in
/// `~/.config/rustyos/reminders.txt` through the `reminders` helper profile.
#[derive(Clone, Debug)]
pub struct RemindersState {
    pub items: Vec<ReminderItem>,
    pub input: String,
    pub status: String,
    pub scroll: usize,
    pub path: PathBuf,
}

pub fn parse_reminders(text: &str) -> Vec<ReminderItem> {
    let mut items = Vec::new();
    for raw in text.lines() {
        if items.len() >= REMINDERS_MAX_ITEMS {
            break;
        }
        let line = raw.trim_end_matches('\r').trim();
        if line.is_empty() {
            continue;
        }
        let (done, rest) = if let Some(rest) = line
            .strip_prefix("[x]")
            .or_else(|| line.strip_prefix("[X]"))
        {
            (true, rest)
        } else if let Some(rest) = line.strip_prefix("[ ]") {
            (false, rest)
        } else {
            (false, line)
        };
        let rest = rest.trim();
        if rest.is_empty() {
            continue;
        }
        items.push(ReminderItem {
            text: rest.chars().take(REMINDERS_MAX_CHARS).collect(),
            done,
        });
    }
    items
}

impl RemindersState {
    pub fn load(home: &Path) -> Self {
        let path = home.join(REMINDERS_RELATIVE_PATH);
        let mut state = Self {
            items: Vec::new(),
            input: String::new(),
            status: "No reminders yet".to_string(),
            scroll: 0,
            path,
        };
        if state.path.exists() {
            match crate::app_sandbox::read_text("reminders", &state.path) {
                Ok(text) => {
                    state.items = parse_reminders(&text);
                    state.status = state.summary();
                }
                Err(error) => {
                    state.status = format!("Cannot read reminders: {error}");
                }
            }
        }
        state
    }

    pub fn open_count(&self) -> usize {
        self.items.iter().filter(|item| !item.done).count()
    }

    pub fn done_count(&self) -> usize {
        self.items.iter().filter(|item| item.done).count()
    }

    pub fn summary(&self) -> String {
        if self.items.is_empty() {
            "No reminders yet".to_string()
        } else {
            format!("{} open, {} done", self.open_count(), self.done_count())
        }
    }

    pub fn push_input(&mut self, ch: char) -> bool {
        if ch.is_control() || self.input.chars().count() >= REMINDERS_MAX_CHARS {
            return false;
        }
        self.input.push(ch);
        true
    }

    pub fn backspace(&mut self) -> bool {
        self.input.pop().is_some()
    }

    /// Append clipboard text to the input. Newlines become spaces and control
    /// characters are skipped. Returns true when the input changed.
    pub fn paste_text(&mut self, text: &str) -> bool {
        let mut changed = false;
        for ch in text.chars() {
            if self.input.chars().count() >= REMINDERS_MAX_CHARS {
                break;
            }
            if ch == '\n' || ch == '\r' || ch == '\t' {
                if self.push_input(' ') {
                    changed = true;
                }
            } else if !ch.is_control() && self.push_input(ch) {
                changed = true;
            }
        }
        changed
    }

    pub fn clear_input(&mut self) -> bool {
        if self.input.is_empty() {
            false
        } else {
            self.input.clear();
            true
        }
    }

    pub fn clamp_scroll(&mut self, visible_rows: usize) {
        let max_scroll = self.items.len().saturating_sub(visible_rows.max(1));
        self.scroll = self.scroll.min(max_scroll);
    }

    pub fn scroll_by(&mut self, delta: i32, visible_rows: usize) -> bool {
        let max_scroll = self.items.len().saturating_sub(visible_rows.max(1));
        let new_scroll = if delta > 0 {
            self.scroll.saturating_sub(delta.unsigned_abs() as usize)
        } else {
            (self.scroll + delta.unsigned_abs() as usize).min(max_scroll)
        };
        if new_scroll != self.scroll {
            self.scroll = new_scroll;
            true
        } else {
            false
        }
    }

    fn serialize(&self) -> String {
        let mut out = String::new();
        for item in &self.items {
            out.push_str(if item.done { "[x] " } else { "[ ] " });
            out.push_str(&item.text);
            out.push('\n');
        }
        out
    }

    fn save(&mut self) -> Result<(), String> {
        match crate::app_sandbox::write_text("reminders", &self.path, &self.serialize()) {
            Ok(()) => {
                self.status = "Saved".to_string();
                Ok(())
            }
            Err(error) => {
                self.status = format!("Cannot save reminders: {error}");
                Err(error)
            }
        }
    }

    pub fn submit_input(&mut self) -> Option<String> {
        let text = self.input.trim().to_string();
        if text.is_empty() {
            self.status = "Type a reminder first".to_string();
            return None;
        }
        if text.chars().count() > REMINDERS_MAX_CHARS {
            self.status = "Reminder is too long".to_string();
            return None;
        }
        if self.items.len() >= REMINDERS_MAX_ITEMS {
            self.status = "Too many reminders".to_string();
            return None;
        }
        self.items.push(ReminderItem { text, done: false });
        self.input.clear();
        let count = self.items.len();
        let saved = self.save().is_ok();
        Some(format!(
            "RUSTYOS_REMINDER_ADDED saved={saved} count={count} open={} done={}",
            self.open_count(),
            self.done_count()
        ))
    }

    pub fn toggle(&mut self, index: usize) -> Option<String> {
        let done = {
            let item = self.items.get_mut(index)?;
            item.done = !item.done;
            item.done
        };
        let saved = self.save().is_ok();
        Some(format!(
            "RUSTYOS_REMINDER_TOGGLED index={index} done={done} saved={saved} open={} done_count={}",
            self.open_count(),
            self.done_count()
        ))
    }

    pub fn delete(&mut self, index: usize) -> Option<String> {
        if index >= self.items.len() {
            return None;
        }
        self.items.remove(index);
        if self.scroll >= self.items.len() {
            self.scroll = self.items.len().saturating_sub(1);
        }
        let saved = self.save().is_ok();
        Some(format!(
            "RUSTYOS_REMINDER_DELETED index={index} saved={saved} count={} open={} done={}",
            self.items.len(),
            self.open_count(),
            self.done_count()
        ))
    }
}

/// One saved calculation shown in the Calculator history panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CalcHistoryEntry {
    pub expr: String,
    pub result: String,
}

/// Most recent calculations kept in memory for the Calculator session.
pub const CALC_HISTORY_MAX: usize = 30;

/// State of the Calculator app.
#[derive(Clone, Debug, Default)]
pub struct CalculatorState {
    pub expr: String,
    pub result: Option<String>,
    pub evaluated: Option<String>,
    pub error: Option<String>,
    pub fresh: bool,
    /// Newest calculation first; capped at `CALC_HISTORY_MAX`.
    pub history: Vec<CalcHistoryEntry>,
    /// First history entry shown in the side panel; 0 shows the newest rows.
    pub history_scroll: usize,
    /// Pending serial log line from the last evaluation.
    event: Option<String>,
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
                let entry = CalcHistoryEntry {
                    expr: self.expr.clone(),
                    result: formatted.clone(),
                };
                self.event = Some(format!(
                    "RUSTYOS_CALC_EVAL expr={} result={formatted}",
                    entry.expr
                ));
                self.history.insert(0, entry);
                self.history.truncate(CALC_HISTORY_MAX);
                self.history_scroll = 0;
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
                let history = std::mem::take(&mut self.history);
                *self = Self::new();
                self.history = history;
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
            // Pressing = again on a fresh result must not add `12 = 12`.
            "=" if self.fresh => false,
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

    /// Return and clear the pending evaluation serial marker.
    pub fn take_event(&mut self) -> Option<String> {
        self.event.take()
    }

    /// Scroll the history panel by `delta` wheel steps (positive is up, toward
    /// newer entries). Returns true when the first visible entry changes.
    pub fn scroll_history(&mut self, delta: i32, visible: usize) -> bool {
        let max_scroll = self.history.len().saturating_sub(visible.max(1));
        let next = if delta > 0 {
            self.history_scroll
                .saturating_sub(delta.unsigned_abs() as usize)
        } else {
            (self.history_scroll + delta.unsigned_abs() as usize).min(max_scroll)
        };
        if next == self.history_scroll {
            false
        } else {
            self.history_scroll = next;
            true
        }
    }

    /// Put a saved result back in the display so it can be reused.
    pub fn recall_history(&mut self, index: usize) -> Option<String> {
        let entry = self.history.get(index)?.clone();
        self.expr = entry.result.clone();
        self.result = Some(entry.result.clone());
        self.evaluated = None;
        self.error = None;
        self.fresh = true;
        Some(format!(
            "RUSTYOS_CALC_HISTORY_RECALL index={index} value={} count={}",
            entry.result,
            self.history.len()
        ))
    }

    pub fn clear_history(&mut self) -> Option<String> {
        if self.history.is_empty() {
            return None;
        }
        self.history.clear();
        self.history_scroll = 0;
        Some("RUSTYOS_CALC_HISTORY_CLEARED".to_string())
    }
}

// ---------- Clock (stopwatch and timer) ----------

pub const CLOCK_TIMER_MIN_MINUTES: u64 = 1;
pub const CLOCK_TIMER_MAX_MINUTES: u64 = 60;
pub const CLOCK_TIMER_DEFAULT_MINUTES: u64 = 5;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StopwatchState {
    pub running: bool,
    pub started_ms: u64,
    pub accumulated_ms: u64,
}

impl StopwatchState {
    pub fn elapsed_ms(&self, now_ms: u64) -> u64 {
        if self.running {
            self.accumulated_ms
                .saturating_add(now_ms.saturating_sub(self.started_ms))
        } else {
            self.accumulated_ms
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimerState {
    pub running: bool,
    pub finished: bool,
    pub duration_ms: u64,
    /// Time left when the timer was last started or paused.
    pub base_remaining_ms: u64,
    pub started_ms: u64,
}

impl TimerState {
    pub fn remaining_ms(&self, now_ms: u64) -> u64 {
        if self.running {
            self.base_remaining_ms
                .saturating_sub(now_ms.saturating_sub(self.started_ms))
        } else {
            self.base_remaining_ms
        }
    }

    pub fn duration_secs(&self) -> u64 {
        self.duration_ms / 1000
    }
}

/// Format elapsed stopwatch time as `MM:SS` or `H:MM:SS`.
pub fn format_stopwatch(ms: u64) -> String {
    let total = ms / 1000;
    let hours = total / 3600;
    let minutes = (total % 3600) / 60;
    let seconds = total % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

/// Format a countdown with whole seconds rounded up, so `05:00` shows until
/// the timer actually finishes.
pub fn format_timer(ms: u64) -> String {
    let secs = ms.div_ceil(1000);
    format!("{:02}:{:02}", secs / 60, secs % 60)
}

/// State of the Clock app: local time, stopwatch, and countdown timer.
/// Times use a monotonic millisecond clock supplied by the caller.
#[derive(Clone, Debug)]
pub struct ClockState {
    pub now_ms: u64,
    pub unix_secs: u64,
    pub stopwatch: StopwatchState,
    pub timer: TimerState,
    pub status: String,
}

impl ClockState {
    pub fn new(now_ms: u64, unix_secs: u64) -> Self {
        let duration_ms = CLOCK_TIMER_DEFAULT_MINUTES * 60_000;
        Self {
            now_ms,
            unix_secs,
            stopwatch: StopwatchState::default(),
            timer: TimerState {
                running: false,
                finished: false,
                duration_ms,
                base_remaining_ms: duration_ms,
                started_ms: now_ms,
            },
            status: "Ready".to_string(),
        }
    }

    /// Update the wall-clock seconds used by the header. Returns true on change.
    pub fn set_unix(&mut self, unix_secs: u64) -> bool {
        if self.unix_secs == unix_secs {
            false
        } else {
            self.unix_secs = unix_secs;
            true
        }
    }

    pub fn needs_tick(&self) -> bool {
        self.stopwatch.running || self.timer.running
    }

    pub fn stopwatch_elapsed_ms(&self) -> u64 {
        self.stopwatch.elapsed_ms(self.now_ms)
    }

    pub fn stopwatch_seconds(&self) -> u64 {
        self.stopwatch_elapsed_ms() / 1000
    }

    pub fn timer_remaining_ms(&self) -> u64 {
        self.timer.remaining_ms(self.now_ms)
    }

    pub fn timer_seconds(&self) -> u64 {
        self.timer_remaining_ms().div_ceil(1000)
    }

    fn refresh_status(&mut self) {
        self.status = if self.timer.finished {
            "Time's up!".to_string()
        } else if self.timer.running && self.stopwatch.running {
            "Stopwatch and timer running".to_string()
        } else if self.timer.running {
            "Timer running".to_string()
        } else if self.stopwatch.running {
            "Stopwatch running".to_string()
        } else if self.stopwatch.accumulated_ms > 0
            || self.timer.base_remaining_ms != self.timer.duration_ms
        {
            "Paused".to_string()
        } else {
            "Ready".to_string()
        };
    }

    /// Move the live clock forward. Returns a marker when the timer finishes.
    pub fn advance(&mut self, now_ms: u64) -> Option<String> {
        if now_ms > self.now_ms {
            self.now_ms = now_ms;
        }
        if self.timer.running && self.timer.remaining_ms(self.now_ms) == 0 {
            self.timer.running = false;
            self.timer.finished = true;
            self.timer.base_remaining_ms = 0;
            self.refresh_status();
            return Some("RUSTYOS_CLOCK_TIMER_DONE".to_string());
        }
        None
    }

    /// Advance from the session loop. Redraw only when a displayed second or
    /// the finished state changes, so a 250 ms wake does not redraw every time.
    pub fn tick(&mut self, now_ms: u64) -> (Option<String>, bool) {
        if !self.needs_tick() {
            return (None, false);
        }
        let before = (
            self.stopwatch_seconds(),
            self.timer_seconds(),
            self.timer.finished,
        );
        let marker = self.advance(now_ms);
        let after = (
            self.stopwatch_seconds(),
            self.timer_seconds(),
            self.timer.finished,
        );
        (marker, before != after)
    }

    pub fn toggle_stopwatch(&mut self, now_ms: u64) -> String {
        self.advance(now_ms);
        if self.stopwatch.running {
            self.stopwatch.accumulated_ms = self.stopwatch.elapsed_ms(now_ms);
            self.stopwatch.running = false;
            self.refresh_status();
            format!(
                "RUSTYOS_CLOCK_STOPWATCH state=paused elapsed_ms={}",
                self.stopwatch.accumulated_ms
            )
        } else {
            self.stopwatch.started_ms = now_ms;
            self.stopwatch.running = true;
            self.refresh_status();
            format!(
                "RUSTYOS_CLOCK_STOPWATCH state=started elapsed_ms={}",
                self.stopwatch.accumulated_ms
            )
        }
    }

    pub fn reset_stopwatch(&mut self, now_ms: u64) -> String {
        self.advance(now_ms);
        self.stopwatch = StopwatchState::default();
        self.refresh_status();
        "RUSTYOS_CLOCK_STOPWATCH state=reset elapsed_ms=0".to_string()
    }

    /// Add or remove whole minutes while the timer is not running.
    pub fn adjust_timer(&mut self, delta_minutes: i64, now_ms: u64) -> Option<String> {
        self.advance(now_ms);
        if self.timer.running {
            return None;
        }
        let current = self.timer.duration_ms / 60_000;
        let next = (current as i64 + delta_minutes).clamp(
            CLOCK_TIMER_MIN_MINUTES as i64,
            CLOCK_TIMER_MAX_MINUTES as i64,
        ) as u64;
        if next == current {
            return None;
        }
        let duration_ms = next * 60_000;
        self.timer.duration_ms = duration_ms;
        self.timer.base_remaining_ms = duration_ms;
        self.timer.finished = false;
        self.refresh_status();
        Some(format!(
            "RUSTYOS_CLOCK_TIMER action=adjust duration_s={}",
            next * 60
        ))
    }

    pub fn toggle_timer(&mut self, now_ms: u64) -> String {
        self.advance(now_ms);
        if self.timer.running {
            self.timer.base_remaining_ms = self.timer.remaining_ms(now_ms);
            self.timer.running = false;
            self.refresh_status();
            return format!(
                "RUSTYOS_CLOCK_TIMER state=paused remaining_ms={}",
                self.timer.base_remaining_ms
            );
        }
        if self.timer.finished || self.timer.base_remaining_ms == 0 {
            self.timer.base_remaining_ms = self.timer.duration_ms;
            self.timer.finished = false;
        }
        self.timer.started_ms = now_ms;
        self.timer.running = true;
        self.refresh_status();
        format!(
            "RUSTYOS_CLOCK_TIMER state=started duration_s={} remaining_ms={}",
            self.timer.duration_secs(),
            self.timer.base_remaining_ms
        )
    }

    pub fn reset_timer(&mut self, now_ms: u64) -> String {
        self.advance(now_ms);
        self.timer.running = false;
        self.timer.finished = false;
        self.timer.base_remaining_ms = self.timer.duration_ms;
        self.refresh_status();
        format!(
            "RUSTYOS_CLOCK_TIMER state=reset duration_s={}",
            self.timer.duration_secs()
        )
    }
}

// ---------- Preview (PNG image viewer) ----------

/// Largest image file Preview accepts; matches the app-sandbox read cap.
pub const PREVIEW_MAX_FILE_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewZoom {
    Fit,
    Percent(u32),
}

impl PreviewZoom {
    pub const STEPS: [PreviewZoom; 4] = [
        PreviewZoom::Fit,
        PreviewZoom::Percent(50),
        PreviewZoom::Percent(100),
        PreviewZoom::Percent(200),
    ];

    pub fn label(self) -> String {
        match self {
            PreviewZoom::Fit => "Fit".to_string(),
            PreviewZoom::Percent(percent) => format!("{percent}%"),
        }
    }

    /// Short id used in serial markers (`fit`, `50`, `100`, `200`).
    pub fn id(self) -> &'static str {
        match self {
            PreviewZoom::Fit => "fit",
            PreviewZoom::Percent(50) => "50",
            PreviewZoom::Percent(100) => "100",
            PreviewZoom::Percent(200) => "200",
            PreviewZoom::Percent(_) => "custom",
        }
    }

    fn index(self) -> usize {
        Self::STEPS
            .iter()
            .position(|step| *step == self)
            .unwrap_or(0)
    }

    /// From Fit, zoom in goes straight to 100%; finer steps follow.
    pub fn zoom_in(self) -> Self {
        if self == PreviewZoom::Fit {
            PreviewZoom::Percent(100)
        } else {
            Self::STEPS[(self.index() + 1).min(Self::STEPS.len() - 1)]
        }
    }

    /// From Fit, zoom out stays at Fit.
    pub fn zoom_out(self) -> Self {
        if self == PreviewZoom::Fit {
            PreviewZoom::Fit
        } else {
            Self::STEPS[self.index().saturating_sub(1)]
        }
    }
}

/// Milliseconds each slideshow image stays on screen.
pub const PREVIEW_SLIDE_MS: u64 = 3000;

/// State of the Preview app. Images are decoded once when opened; zoom and
/// rotation changes only affect drawing.
#[derive(Clone, Debug)]
pub struct PreviewState {
    pub path: Option<PathBuf>,
    pub file_name: String,
    pub image: Option<glass_render::Canvas>,
    pub zoom: PreviewZoom,
    /// Clockwise rotation in degrees: 0, 90, 180, or 270.
    pub rotation: u16,
    /// Image files in the opened file's folder, in folder order.
    pub slides: Vec<PathBuf>,
    pub slide_index: usize,
    pub slideshow: bool,
    pub slide_started_ms: u64,
}

impl PreviewState {
    pub fn empty() -> Self {
        Self {
            path: None,
            file_name: String::new(),
            image: None,
            zoom: PreviewZoom::Fit,
            rotation: 0,
            slides: Vec::new(),
            slide_index: 0,
            slideshow: false,
            slide_started_ms: 0,
        }
    }

    /// Decode image bytes read from `path` and build a Preview state.
    /// Supports PNG, JPEG, GIF (first frame), and WebP.
    pub fn open(path: PathBuf, bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > PREVIEW_MAX_FILE_BYTES {
            return Err(format!(
                "file is too large ({} bytes; limit {PREVIEW_MAX_FILE_BYTES})",
                bytes.len()
            ));
        }
        let image = glass_render::Canvas::load_image_bytes(bytes)?;
        let file_name = path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| path.display().to_string());
        Ok(Self {
            path: Some(path),
            file_name,
            image: Some(image),
            zoom: PreviewZoom::Fit,
            rotation: 0,
            slides: Vec::new(),
            slide_index: 0,
            slideshow: false,
            slide_started_ms: 0,
        })
    }

    /// Fill `slides` from the image's folder so slideshow can step through
    /// sibling images.
    pub fn load_slides(&mut self) {
        self.slides.clear();
        self.slide_index = 0;
        let Some(path) = &self.path else {
            return;
        };
        let Some(parent) = path.parent() else {
            return;
        };
        let Ok(entries) = crate::app_sandbox::list_dir(parent) else {
            return;
        };
        for entry in entries {
            if entry.is_dir {
                continue;
            }
            let candidate = parent.join(&entry.name);
            if is_preview_image_path(&candidate) {
                if self.path.as_deref() == Some(candidate.as_path()) {
                    self.slide_index = self.slides.len();
                }
                self.slides.push(candidate);
            }
        }
        if self.slides.is_empty() {
            if let Some(path) = &self.path {
                self.slides.push(path.clone());
            }
        }
    }

    pub fn can_slideshow(&self) -> bool {
        self.slides.len() > 1
    }

    /// Rotate the view 90 degrees clockwise. Returns a serial marker.
    pub fn rotate_cw(&mut self) -> Option<String> {
        self.image.as_ref()?;
        self.rotation = (self.rotation + 90) % 360;
        Some(format!("RUSTYOS_PREVIEW_ROTATE degrees={}", self.rotation))
    }

    /// Start or stop the slideshow. Returns a serial marker on change.
    pub fn toggle_slideshow(&mut self, now_ms: u64) -> Option<String> {
        if self.image.is_none() || !self.can_slideshow() {
            return None;
        }
        self.slideshow = !self.slideshow;
        self.slide_started_ms = now_ms;
        Some(format!(
            "RUSTYOS_PREVIEW_SLIDESHOW state={}",
            if self.slideshow { "started" } else { "stopped" }
        ))
    }

    pub fn needs_tick(&self) -> bool {
        self.slideshow
    }

    /// Advance the slideshow when its dwell time has passed. Returns the
    /// marker to log (or None) and whether the window must redraw.
    pub fn tick_slideshow(&mut self, now_ms: u64) -> (Option<String>, bool) {
        if !self.slideshow || self.slides.len() < 2 {
            return (None, false);
        }
        if now_ms.saturating_sub(self.slide_started_ms) < PREVIEW_SLIDE_MS {
            return (None, false);
        }
        let next_index = (self.slide_index + 1) % self.slides.len();
        let next_path = self.slides[next_index].clone();
        let loaded = crate::app_sandbox::read_bytes("files", &next_path)
            .ok()
            .and_then(|bytes| PreviewState::open(next_path.clone(), &bytes).ok());
        let Some(next) = loaded else {
            self.slideshow = false;
            return (
                Some("RUSTYOS_PREVIEW_SLIDESHOW state=stopped error=read".to_string()),
                true,
            );
        };
        self.path = next.path;
        self.file_name = next.file_name;
        self.image = next.image;
        self.rotation = 0;
        self.slide_index = next_index;
        self.slide_started_ms = now_ms;
        (
            Some(format!(
                "RUSTYOS_PREVIEW_SLIDE index={next_index} path={}",
                self.path
                    .as_ref()
                    .map(|path| path.display().to_string())
                    .unwrap_or_default()
            )),
            true,
        )
    }

    pub fn dimensions(&self) -> Option<(u32, u32)> {
        self.image
            .as_ref()
            .map(|image| (image.width(), image.height()))
    }

    pub fn zoom_label(&self) -> String {
        self.zoom.label()
    }

    fn set_zoom(&mut self, zoom: PreviewZoom) -> Option<String> {
        if self.image.is_none() || self.zoom == zoom {
            return None;
        }
        self.zoom = zoom;
        Some(format!("RUSTYOS_PREVIEW_ZOOM zoom={}", zoom.id()))
    }

    pub fn zoom_in(&mut self) -> Option<String> {
        self.set_zoom(self.zoom.zoom_in())
    }

    pub fn zoom_out(&mut self) -> Option<String> {
        self.set_zoom(self.zoom.zoom_out())
    }

    pub fn reset_zoom(&mut self) -> Option<String> {
        self.set_zoom(PreviewZoom::Fit)
    }
}

/// State of the Calendar app: current month view and selected day.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CalendarState {
    pub today_unix: u64,
    pub view_year: i64,
    pub view_month: u32,
    pub selected: Option<(i64, u32, u32)>,
}

impl CalendarState {
    pub fn new(today_unix: u64) -> Self {
        let today = clock::date_from_unix(today_unix);
        Self {
            today_unix,
            view_year: today.year,
            view_month: today.month,
            selected: Some((today.year, today.month, today.day)),
        }
    }

    pub fn today(&self) -> clock::DateParts {
        clock::date_from_unix(self.today_unix)
    }

    pub fn set_today_unix(&mut self, unix_secs: u64, follow_today: bool) {
        self.today_unix = unix_secs;
        if follow_today {
            let today = self.today();
            self.view_year = today.year;
            self.view_month = today.month;
        }
    }

    pub fn go_month(&mut self, delta: i32) {
        let (year, month) = clock::shift_month(self.view_year, self.view_month, delta);
        self.view_year = year;
        self.view_month = month;
        self.selected = None;
    }

    pub fn go_today(&mut self) {
        let today = self.today();
        self.view_year = today.year;
        self.view_month = today.month;
        self.selected = Some((today.year, today.month, today.day));
    }

    pub fn select_day(&mut self, day: u32) {
        if day >= 1 && day <= clock::days_in_month(self.view_year, self.view_month) {
            self.selected = Some((self.view_year, self.view_month, day));
        }
    }

    /// 42 calendar cells (six weeks), Sunday first, with `None` for padding.
    pub fn month_grid(&self) -> Vec<Option<u32>> {
        let leading = clock::weekday_for_date(self.view_year, self.view_month, 1);
        let days = clock::days_in_month(self.view_year, self.view_month);
        let mut cells = Vec::with_capacity(42);
        for index in 0..42u32 {
            if index < leading as u32 || index >= leading as u32 + days {
                cells.push(None);
            } else {
                cells.push(Some(index - leading as u32 + 1));
            }
        }
        cells
    }

    pub fn is_today(&self, year: i64, month: u32, day: u32) -> bool {
        let today = self.today();
        today.year == year && today.month == month && today.day == day
    }

    pub fn summary(&self) -> String {
        match self.selected {
            Some((year, month, day)) => clock::long_date(year, month, day),
            None => {
                let today = self.today();
                format!(
                    "Today is {}",
                    clock::long_date(today.year, today.month, today.day)
                )
            }
        }
    }
}

/// One process row shown by Activity Monitor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessInfo {
    pub pid: u32,
    pub name: String,
    pub state: char,
    pub rss_kb: u64,
}

/// Snapshot of Linux `/proc` statistics shown by Activity Monitor.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SystemSample {
    pub available: bool,
    pub cpu_busy_percent: Option<f32>,
    pub load_one: f32,
    pub load_five: f32,
    pub load_fifteen: f32,
    pub mem_total_kb: u64,
    pub mem_available_kb: u64,
    pub uptime_secs: u64,
    pub process_count: usize,
    pub processes: Vec<ProcessInfo>,
}

impl SystemSample {
    pub fn memory_used_kb(&self) -> u64 {
        self.mem_total_kb.saturating_sub(self.mem_available_kb)
    }

    pub fn memory_percent(&self) -> f32 {
        if self.mem_total_kb == 0 {
            0.0
        } else {
            (self.memory_used_kb() as f32 / self.mem_total_kb as f32 * 100.0).clamp(0.0, 100.0)
        }
    }
}

/// State of the Activity Monitor app. Reads `/proc` directly; the session
/// Landlock policy already grants read-only access to `/proc`.
#[derive(Clone, Debug)]
pub struct MonitorState {
    pub sample: SystemSample,
    pub previous_cpu: Option<(u64, u64)>,
    pub status: String,
    pub refresh_count: u64,
}

impl Default for MonitorState {
    fn default() -> Self {
        Self::new()
    }
}

impl MonitorState {
    pub fn new() -> Self {
        let mut state = Self {
            sample: SystemSample::default(),
            previous_cpu: None,
            status: "Starting sample".to_string(),
            refresh_count: 0,
        };
        state.refresh();
        state
    }

    pub fn refresh(&mut self) {
        self.refresh_from(Path::new("/proc"));
    }

    /// Read one sample from a procfs root (also used by host unit tests).
    pub fn refresh_from(&mut self, proc_root: &Path) {
        self.refresh_count = self.refresh_count.saturating_add(1);
        match sample_system(proc_root, self.previous_cpu) {
            Ok((sample, cpu)) => {
                self.sample = sample;
                self.previous_cpu = Some(cpu);
                self.status = format!("Updated - sample {}", self.refresh_count);
            }
            Err(error) => {
                self.sample.available = false;
                self.sample.processes.clear();
                self.status = format!("System statistics unavailable: {error}");
            }
        }
    }
}

/// CPU totals `(total_jiffies, idle_jiffies)` from `/proc/stat`.
pub fn parse_cpu_times(text: &str) -> Option<(u64, u64)> {
    let line = text.lines().find(|line| line.starts_with("cpu "))?;
    let values: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        .filter_map(|value| value.parse().ok())
        .collect();
    if values.len() < 4 {
        return None;
    }
    let total: u64 = values.iter().take(8).sum();
    let idle = values[3] + values.get(4).copied().unwrap_or(0);
    Some((total, idle))
}

pub fn parse_meminfo_kb(text: &str, key: &str) -> Option<u64> {
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix(key) {
            let rest = rest.trim_start_matches(':').trim_start();
            return rest.split_whitespace().next()?.parse().ok();
        }
    }
    None
}

pub fn parse_loadavg(text: &str) -> (f32, f32, f32) {
    let mut values = text.split_whitespace();
    let one = values.next().and_then(|v| v.parse().ok()).unwrap_or(0.0);
    let five = values.next().and_then(|v| v.parse().ok()).unwrap_or(0.0);
    let fifteen = values.next().and_then(|v| v.parse().ok()).unwrap_or(0.0);
    (one, five, fifteen)
}

pub fn parse_uptime_secs(text: &str) -> u64 {
    text.split_whitespace()
        .next()
        .and_then(|value| value.parse::<f64>().ok())
        .map(|secs| secs.max(0.0) as u64)
        .unwrap_or(0)
}

/// Parse one `/proc/<pid>/stat` line. Returns `None` for malformed rows.
pub fn parse_process_stat(pid: u32, text: &str) -> Option<ProcessInfo> {
    let open = text.find('(')?;
    let close = text.rfind(')')?;
    if close <= open {
        return None;
    }
    let name = text[open + 1..close].to_string();
    let rest = text[close + 1..].trim_start();
    let mut fields = rest.split_whitespace();
    let state = fields.next()?.chars().next()?;
    // Field 24 of proc(5) stat is RSS in pages; after `state` it is offset 20.
    let rss_pages: u64 = fields.nth(20)?.parse().ok()?;
    Some(ProcessInfo {
        pid,
        name,
        state,
        rss_kb: rss_pages.saturating_mul(4),
    })
}

fn read_processes(proc_root: &Path) -> Vec<ProcessInfo> {
    let mut processes = Vec::new();
    let Ok(entries) = fs::read_dir(proc_root) else {
        return processes;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let Ok(pid) = name.parse::<u32>() else {
            continue;
        };
        let Ok(text) = fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        if let Some(process) = parse_process_stat(pid, &text) {
            processes.push(process);
        }
    }
    processes.sort_by(|a, b| b.rss_kb.cmp(&a.rss_kb).then_with(|| a.pid.cmp(&b.pid)));
    processes
}

fn sample_system(
    proc_root: &Path,
    previous_cpu: Option<(u64, u64)>,
) -> Result<(SystemSample, (u64, u64)), String> {
    let stat = fs::read_to_string(proc_root.join("stat"))
        .map_err(|error| format!("read {}: {error}", proc_root.join("stat").display()))?;
    let cpu = parse_cpu_times(&stat).ok_or_else(|| "malformed /proc/stat".to_string())?;
    let meminfo = fs::read_to_string(proc_root.join("meminfo")).unwrap_or_default();
    let loadavg = fs::read_to_string(proc_root.join("loadavg")).unwrap_or_default();
    let uptime = fs::read_to_string(proc_root.join("uptime")).unwrap_or_default();
    let (load_one, load_five, load_fifteen) = parse_loadavg(&loadavg);
    let processes = read_processes(proc_root);
    let cpu_busy_percent = previous_cpu.and_then(|(prev_total, prev_idle)| {
        let delta_total = cpu.0.saturating_sub(prev_total);
        if delta_total == 0 {
            return None;
        }
        let delta_idle = cpu.1.saturating_sub(prev_idle).min(delta_total);
        Some(
            ((delta_total.saturating_sub(delta_idle)) as f32 / delta_total as f32 * 100.0)
                .clamp(0.0, 100.0),
        )
    });
    let sample = SystemSample {
        available: true,
        cpu_busy_percent,
        load_one,
        load_five,
        load_fifteen,
        mem_total_kb: parse_meminfo_kb(&meminfo, "MemTotal").unwrap_or(0),
        mem_available_kb: parse_meminfo_kb(&meminfo, "MemAvailable")
            .or_else(|| parse_meminfo_kb(&meminfo, "MemFree"))
            .unwrap_or(0),
        uptime_secs: parse_uptime_secs(&uptime),
        process_count: processes.len(),
        processes,
    };
    Ok((sample, cpu))
}

pub fn format_uptime(secs: u64) -> String {
    let days = secs / 86_400;
    let hours = (secs % 86_400) / 3_600;
    let minutes = (secs % 3_600) / 60;
    if days > 0 {
        format!("{days}d {hours}h {minutes}m")
    } else if hours > 0 {
        format!("{hours}h {minutes}m")
    } else {
        format!("{minutes}m {}s", secs % 60)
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

// ---------- App Installer state ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallerTab {
    Available,
    Installed,
    Runtimes,
}

impl InstallerTab {
    pub const ALL: [InstallerTab; 3] = [
        InstallerTab::Available,
        InstallerTab::Installed,
        InstallerTab::Runtimes,
    ];

    pub fn label(self) -> &'static str {
        match self {
            InstallerTab::Available => "Available",
            InstallerTab::Installed => "Installed",
            InstallerTab::Runtimes => "Runtimes",
        }
    }
}

#[derive(Clone, Debug)]
pub struct InstallerState {
    pub tab: InstallerTab,
    pub packages: Vec<crate::compat::PackageProbe>,
    pub installed: Vec<crate::compat::InstalledApp>,
    pub runtimes: Vec<crate::compat::RuntimeStatus>,
    pub selected_package: Option<PathBuf>,
    pub selected_installed: Option<String>,
    pub scroll: usize,
    pub status: String,
    pub output: Vec<String>,
    pub confirm_remove: Option<String>,
}

fn marker_field(text: &str) -> String {
    text.chars()
        .map(|ch| {
            if ch == '"' || ch.is_control() {
                ' '
            } else {
                ch
            }
        })
        .collect::<String>()
        .trim()
        .to_string()
}

impl InstallerState {
    pub fn new(home: &Path) -> Self {
        let mut state = Self {
            tab: InstallerTab::Available,
            packages: Vec::new(),
            installed: Vec::new(),
            runtimes: Vec::new(),
            selected_package: None,
            selected_installed: None,
            scroll: 0,
            status: String::new(),
            output: Vec::new(),
            confirm_remove: None,
        };
        state.refresh(home);
        state.status = if state.packages.is_empty() {
            "Place a package in ~/Downloads or ~/Desktop, then Refresh.".to_string()
        } else {
            format!(
                "{} package(s) found. Select a file to inspect or install.",
                state.packages.len()
            )
        };
        state
    }

    pub fn refresh(&mut self, home: &Path) {
        self.packages = crate::compat::scan_packages(home);
        self.installed = crate::compat::scan_installed(home);
        self.runtimes = crate::compat::runtime_statuses(home);
        let package_still_there = self
            .selected_package
            .as_ref()
            .is_some_and(|path| self.packages.iter().any(|probe| &probe.path == path));
        if !package_still_there {
            self.selected_package = self.packages.first().map(|probe| probe.path.clone());
        }
        let installed_still_there = self
            .selected_installed
            .as_deref()
            .is_some_and(|id| self.installed.iter().any(|app| app.id == id));
        if !installed_still_there {
            self.selected_installed = self.installed.first().map(|app| app.id.clone());
        }
        if self
            .confirm_remove
            .as_deref()
            .is_some_and(|id| !self.installed.iter().any(|app| app.id == id))
        {
            self.confirm_remove = None;
        }
    }

    pub fn row_count(&self) -> usize {
        match self.tab {
            InstallerTab::Available => self.packages.len(),
            InstallerTab::Installed => self.installed.len(),
            InstallerTab::Runtimes => self.runtimes.len(),
        }
    }

    pub fn selected_package(&self) -> Option<&crate::compat::PackageProbe> {
        let selected = self.selected_package.as_ref()?;
        self.packages.iter().find(|probe| &probe.path == selected)
    }

    pub fn selected_installed(&self) -> Option<&crate::compat::InstalledApp> {
        let selected = self.selected_installed.as_deref()?;
        self.installed.iter().find(|app| app.id == selected)
    }

    pub fn selected_index(&self) -> Option<usize> {
        match self.tab {
            InstallerTab::Available => {
                let selected = self.selected_package.as_ref()?;
                self.packages
                    .iter()
                    .position(|probe| &probe.path == selected)
            }
            InstallerTab::Installed => {
                let selected = self.selected_installed.as_deref()?;
                self.installed.iter().position(|app| app.id == selected)
            }
            InstallerTab::Runtimes => None,
        }
    }

    pub fn set_tab(&mut self, tab: InstallerTab) {
        if self.tab != tab {
            self.tab = tab;
            self.scroll = 0;
            self.confirm_remove = None;
        }
    }

    pub fn select_package(&mut self, path: PathBuf) {
        self.selected_package = Some(path);
        self.confirm_remove = None;
        self.output.clear();
    }

    pub fn select_installed(&mut self, id: String) {
        self.selected_installed = Some(id);
        self.confirm_remove = None;
        self.output.clear();
    }

    pub fn refresh_action(&mut self, home: &Path) {
        self.refresh(home);
        self.confirm_remove = None;
        self.output.clear();
        self.status = format!(
            "Rescanned: {} package(s), {} installed app(s).",
            self.packages.len(),
            self.installed.len()
        );
    }

    fn push_output(&mut self, line: impl Into<String>) {
        self.output.push(line.into());
        if self.output.len() > 40 {
            let extra = self.output.len() - 40;
            self.output.drain(0..extra);
        }
    }

    pub fn install_selected(&mut self, home: &Path) -> String {
        let Some(probe) = self.selected_package().cloned() else {
            self.status = "Select a package first.".to_string();
            return "RUSTYOS_INSTALLER action=install ok=false error=\"no package selected\""
                .to_string();
        };
        let file = marker_field(&probe.file_name);
        self.confirm_remove = None;
        match crate::compat::install_package(home, &probe.path) {
            Ok(app) => {
                self.status = format!("Installed {} ({})", app.name, app.format.short_label());
                self.output.clear();
                self.push_output(format!(
                    "Installed {} to ~/Applications/{}",
                    app.name, app.id
                ));
                if let Some(exec) = &app.exec {
                    self.push_output(format!("Entry: {exec}"));
                }
                for note in &app.notes {
                    self.push_output(format!("Note: {note}"));
                }
                let id = app.id.clone();
                self.refresh(home);
                self.tab = InstallerTab::Installed;
                self.selected_installed = Some(id.clone());
                self.scroll = 0;
                format!(
                    "RUSTYOS_INSTALLER action=install file=\"{file}\" ok=true id={} format={} backend={}",
                    id,
                    app.format.id(),
                    app.backend.id()
                )
            }
            Err(error) => {
                self.status = format!("Install failed: {error}");
                self.output.clear();
                self.push_output(format!("Install failed: {error}"));
                format!(
                    "RUSTYOS_INSTALLER action=install file=\"{file}\" ok=false error=\"{}\"",
                    marker_field(&error)
                )
            }
        }
    }

    pub fn run_selected(&mut self, home: &Path) -> String {
        let Some(app) = self.selected_installed().cloned() else {
            self.status = "Select an installed app first.".to_string();
            return "RUSTYOS_INSTALLER_RUN ok=false error=\"no app selected\"".to_string();
        };
        self.confirm_remove = None;
        match crate::compat::launch_installed(home, &app.id) {
            Ok(outcome) => {
                if let Ok(status) = std::fs::read_to_string("/tmp/rustyos-app-sandbox.status") {
                    let status = status.trim();
                    if !status.is_empty() {
                        eprintln!("RUSTYOS_APP_SANDBOX {status}");
                    }
                }
                let code = outcome
                    .exit_code
                    .map(|code| code.to_string())
                    .unwrap_or_else(|| "none".to_string());
                let limit = crate::compat::timeout_secs(outcome.backend);
                self.status = if outcome.ok {
                    format!("{} ran (exit {code})", outcome.name)
                } else if outcome.timed_out {
                    format!("{} is still running; stopped after {limit} s", outcome.name)
                } else {
                    format!("{} exited with {code}", outcome.name)
                };
                self.output.clear();
                self.push_output(format!("$ {}  [{}]", outcome.name, outcome.backend.label()));
                if outcome.output.is_empty() {
                    self.push_output("(no output)");
                } else {
                    for line in outcome.output.lines().take(32) {
                        self.push_output(line.to_string());
                    }
                }
                let first_line = outcome.output.lines().next().unwrap_or("");
                format!(
                    "RUSTYOS_INSTALLER_RUN id={} backend={} exit={} ok={} timed_out={} output=\"{}\"",
                    outcome.app_id,
                    outcome.backend.id(),
                    code,
                    outcome.ok,
                    outcome.timed_out,
                    marker_field(first_line)
                )
            }
            Err(error) => {
                self.status = format!("Cannot run: {error}");
                self.output.clear();
                self.push_output(format!("Cannot run {}", app.name));
                self.push_output(error.clone());
                format!(
                    "RUSTYOS_INSTALLER_RUN id={} backend={} ok=false error=\"{}\"",
                    app.id,
                    app.backend.id(),
                    marker_field(&error)
                )
            }
        }
    }

    /// First click arms the remove confirmation; the second removes the app.
    pub fn remove_selected(&mut self, home: &Path) -> Option<String> {
        let Some(app) = self.selected_installed().cloned() else {
            self.status = "Select an installed app first.".to_string();
            return None;
        };
        if self.confirm_remove.as_deref() != Some(app.id.as_str()) {
            self.confirm_remove = Some(app.id.clone());
            self.status = format!("Click Remove again to delete {}", app.name);
            return None;
        }
        self.confirm_remove = None;
        match crate::compat::remove_installed(home, &app.id) {
            Ok(removed) => {
                self.refresh(home);
                self.status = format!("Removed {}", removed.name);
                self.output.clear();
                self.scroll = 0;
                Some(format!(
                    "RUSTYOS_INSTALLER_REMOVE id={} ok=true",
                    removed.id
                ))
            }
            Err(error) => {
                self.status = format!("Remove failed: {error}");
                Some(format!(
                    "RUSTYOS_INSTALLER_REMOVE id={} ok=false error=\"{}\"",
                    app.id,
                    marker_field(&error)
                ))
            }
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
    Calendar(CalendarState),
    Activity(MonitorState),
    Installer(InstallerState),
    Reminders(RemindersState),
    Clock(ClockState),
    Preview(PreviewState),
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
            AppState::Calendar(_) => AppKind::Calendar,
            AppState::Activity(_) => AppKind::Activity,
            AppState::Installer(_) => AppKind::Installer,
            AppState::Reminders(_) => AppKind::Reminders,
            AppState::Clock(_) => AppKind::Clock,
            AppState::Preview(_) => AppKind::Preview,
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
    fn calendar_state_tracks_today_and_month_navigation() {
        let mut calendar = CalendarState::new(1_797_638_400); // Sat 19 Dec 2026
        assert_eq!((calendar.view_year, calendar.view_month), (2026, 12));
        assert_eq!(calendar.selected, Some((2026, 12, 19)));
        let grid = calendar.month_grid();
        assert_eq!(grid.len(), 42);
        assert_eq!(grid[0], None);
        assert_eq!(grid[1], None);
        assert_eq!(grid[2], Some(1));
        assert_eq!(grid[32], Some(31));
        assert!(calendar.summary().contains("19 December 2026"));
        calendar.go_month(1);
        assert_eq!((calendar.view_year, calendar.view_month), (2027, 1));
        assert_eq!(calendar.selected, None);
        calendar.select_day(15);
        assert_eq!(calendar.selected, Some((2027, 1, 15)));
        calendar.select_day(32);
        assert_eq!(calendar.selected, Some((2027, 1, 15)));
        calendar.go_today();
        assert_eq!(calendar.selected, Some((2026, 12, 19)));
    }

    #[test]
    fn files_prompt_creates_renames_and_trashes_entries() {
        let root = std::env::temp_dir().join(format!("rustyos-files-ops-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let home = root.join("home");
        fs::create_dir_all(home.join("Documents")).unwrap();
        let mut files = FilesState::new(&home);
        files.begin_new_file();
        for ch in "note.txt".chars() {
            files.prompt_push_char(ch);
        }
        assert_eq!(files.confirm_prompt().unwrap().as_deref(), Some("note.txt"));
        assert!(home.join("note.txt").exists());
        assert_eq!(files.selected.as_deref(), Some("note.txt"));

        files.begin_rename().unwrap();
        for ch in "renamed.txt".chars() {
            files.prompt_push_char(ch);
        }
        assert_eq!(
            files.confirm_prompt().unwrap().as_deref(),
            Some("renamed.txt")
        );
        assert!(!home.join("note.txt").exists());
        assert!(home.join("renamed.txt").exists());
        assert_eq!(files.selected.as_deref(), Some("renamed.txt"));

        assert_eq!(files.trash_selected(&home).unwrap(), "renamed.txt");
        assert!(!home.join("renamed.txt").exists());
        assert!(home.join(".local/share/Trash/files/renamed.txt").exists());
        assert!(files.selected.is_none());

        // A second file with the same name gets a numbered Trash copy.
        assert_eq!(files.create_file("renamed.txt").unwrap(), "renamed.txt");
        files.trash_selected(&home).unwrap();
        assert!(home.join(".local/share/Trash/files/renamed 2.txt").exists());
        assert!(files.create_file("renamed.txt").is_ok());

        // Invalid names and duplicate names are refused without changing data.
        assert!(files.create_file("../escape.txt").is_err());
        assert!(files.create_file("renamed.txt").is_err());
        assert!(files.rename_entry("renamed.txt", "bad/name").is_err());

        // Trash itself is protected from being moved into Trash.
        files.open_path(home.join(".local/share"));
        files.selected = Some("Trash".to_string());
        assert!(files.trash_selected(&home).is_err());
        assert!(home.join(".local/share/Trash").exists());
        assert!(valid_entry_name("..").is_err());
        assert!(valid_entry_name(" padded ").is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn app_count_matches_builtin_list() {
        assert_eq!(APP_COUNT, 12);
        assert_eq!(AppKind::ALL.len(), APP_COUNT);
        assert_eq!(AppKind::ALL[6], AppKind::Calendar);
        assert_eq!(AppKind::ALL[7], AppKind::Activity);
        assert_eq!(AppKind::ALL[8], AppKind::Installer);
        assert_eq!(AppKind::ALL[9], AppKind::Reminders);
        assert_eq!(AppKind::ALL[10], AppKind::Clock);
        assert_eq!(AppKind::ALL[11], AppKind::Preview);
        assert_eq!(AppKind::Installer.id(), "installer");
        assert_eq!(AppKind::Installer.name(), "App Installer");
        assert_eq!(AppKind::Installer.icon(), AppIcon::Installer);
        assert_eq!(AppKind::Installer.dock_index(), 8);
        assert_eq!(AppKind::Reminders.id(), "reminders");
        assert_eq!(AppKind::Reminders.name(), "Reminders");
        assert_eq!(AppKind::Reminders.icon(), AppIcon::Reminders);
        assert_eq!(AppKind::Reminders.dock_index(), 9);
        assert_eq!(AppKind::Clock.id(), "clock");
        assert_eq!(AppKind::Clock.name(), "Clock");
        assert_eq!(AppKind::Clock.icon(), AppIcon::Clock);
        assert_eq!(AppKind::Clock.dock_index(), 10);
        assert_eq!(AppKind::Preview.id(), "preview");
        assert_eq!(AppKind::Preview.name(), "Preview");
        assert_eq!(AppKind::Preview.icon(), AppIcon::Preview);
        assert_eq!(AppKind::Preview.dock_index(), 11);
        assert_eq!(filter_apps("clo"), vec![AppKind::Clock]);
        assert_eq!(filter_apps("prev"), vec![AppKind::Preview]);
    }

    #[test]
    fn calculator_history_records_recalls_and_clears() {
        let mut c = CalculatorState::new();
        for ch in "6*7".chars() {
            c.press(&ch.to_string());
        }
        c.press("=");
        assert_eq!(
            c.history,
            vec![CalcHistoryEntry {
                expr: "6*7".to_string(),
                result: "42".to_string()
            }]
        );
        assert_eq!(
            c.take_event().as_deref(),
            Some("RUSTYOS_CALC_EVAL expr=6*7 result=42")
        );
        // A repeated = on a fresh result is a no-op, not a `42 = 42` entry.
        assert!(!c.press("="));
        assert_eq!(c.history.len(), 1);
        assert_eq!(c.display(), "42");
        assert!(c.take_event().is_none());
        // AC clears the entry but keeps the history list.
        c.press("AC");
        assert_eq!(c.history.len(), 1);
        assert_eq!(c.display(), "0");
        for ch in "2+2".chars() {
            c.press(&ch.to_string());
        }
        c.press("=");
        assert_eq!(c.history.len(), 2);
        assert_eq!(c.history[0].result, "4");
        assert_eq!(
            c.take_event().as_deref(),
            Some("RUSTYOS_CALC_EVAL expr=2+2 result=4")
        );
        let marker = c.recall_history(1).unwrap();
        assert_eq!(
            marker,
            "RUSTYOS_CALC_HISTORY_RECALL index=1 value=42 count=2"
        );
        assert_eq!(c.display(), "42");
        assert!(
            c.take_event().is_none(),
            "recall markers are returned once, not stored"
        );
        assert!(c.recall_history(9).is_none());
        assert_eq!(
            c.clear_history().as_deref(),
            Some("RUSTYOS_CALC_HISTORY_CLEARED")
        );
        assert!(c.take_event().is_none());
        assert!(c.history.is_empty());
        assert!(c.clear_history().is_none());
        // The list is capped, newest first.
        for value in 1..=CALC_HISTORY_MAX + 5 {
            for ch in value.to_string().chars() {
                c.press(&ch.to_string());
            }
            c.press("=");
            c.press("AC");
        }
        assert_eq!(c.history.len(), CALC_HISTORY_MAX);
        assert_eq!(c.history[0].result, (CALC_HISTORY_MAX + 5).to_string());
    }

    #[test]
    fn calculator_history_scrolls_through_older_entries() {
        let mut c = CalculatorState::new();
        for value in 1..=10 {
            for ch in value.to_string().chars() {
                c.press(&ch.to_string());
            }
            c.press("=");
        }
        assert_eq!(c.history.len(), 10);
        assert!(!c.scroll_history(1, 6), "already at the newest rows");
        assert!(c.scroll_history(-2, 6));
        assert_eq!(c.history_scroll, 2);
        assert!(c.scroll_history(-99, 6));
        assert_eq!(c.history_scroll, 4, "clamped to entry 4..=9");
        assert!(!c.scroll_history(-1, 6));
        assert!(c.scroll_history(3, 6));
        assert_eq!(c.history_scroll, 1);
        // A new evaluation returns the panel to the newest entry.
        c.press("7");
        c.press("=");
        assert_eq!(c.history_scroll, 0);
        assert_eq!(c.history.len(), 11);
        // Clearing resets the scroll offset too.
        c.scroll_history(-3, 6);
        c.clear_history();
        assert_eq!(c.history_scroll, 0);
    }

    #[test]
    fn clock_state_tracks_stopwatch_and_timer_countdown() {
        let mut clock = ClockState::new(1_000, 1_797_630_000);
        assert!(!clock.needs_tick());
        assert_eq!(format_stopwatch(0), "00:00");
        assert_eq!(format_stopwatch(3_661_000), "1:01:01");
        assert_eq!(format_timer(300_000), "05:00");
        assert_eq!(format_timer(1), "00:01");
        assert_eq!(format_timer(0), "00:00");

        let marker = clock.toggle_stopwatch(1_000);
        assert!(marker.contains("state=started"), "{marker}");
        assert!(clock.needs_tick());
        let (marker, redraw) = clock.tick(2_500);
        assert!(marker.is_none());
        assert!(redraw, "a new displayed second redraws");
        assert_eq!(clock.stopwatch_seconds(), 1);
        assert!(!clock.tick(2_600).1, "same second does not redraw");
        let marker = clock.toggle_stopwatch(3_000);
        assert!(marker.contains("state=paused"), "{marker}");
        assert!(marker.contains("elapsed_ms=2000"), "{marker}");
        assert!(!clock.stopwatch.running);
        assert!(!clock.needs_tick());
        clock.reset_stopwatch(3_100);
        assert_eq!(clock.stopwatch_elapsed_ms(), 0);
        assert_eq!(clock.status, "Ready");

        // Timer: adjust, start, pause, resume, finish, restart, reset.
        assert_eq!(clock.timer.duration_secs(), 300);
        let marker = clock.adjust_timer(1, 3_200).unwrap();
        assert!(marker.contains("duration_s=360"), "{marker}");
        let marker = clock.toggle_timer(3_300);
        assert!(marker.contains("state=started duration_s=360"), "{marker}");
        assert!(
            clock.adjust_timer(1, 3_400).is_none(),
            "locked while running"
        );
        let (marker, redraw) = clock.tick(3_300 + 60_000);
        assert!(marker.is_none());
        assert!(redraw);
        assert_eq!(format_timer(clock.timer_remaining_ms()), "05:00");
        let marker = clock.toggle_timer(3_300 + 60_000);
        assert!(
            marker.contains("state=paused remaining_ms=300000"),
            "{marker}"
        );
        let marker = clock.toggle_timer(3_300 + 70_000);
        assert!(marker.contains("state=started duration_s=360"), "{marker}");
        let (marker, redraw) = clock.tick(3_300 + 70_000 + 300_000);
        assert_eq!(marker.as_deref(), Some("RUSTYOS_CLOCK_TIMER_DONE"));
        assert!(redraw);
        assert!(clock.timer.finished && !clock.timer.running);
        assert_eq!(clock.status, "Time's up!");
        assert_eq!(format_timer(clock.timer_remaining_ms()), "00:00");
        assert!(!clock.needs_tick());
        let marker = clock.toggle_timer(500_000);
        assert!(marker.contains("state=started duration_s=360"), "{marker}");
        assert_eq!(
            clock.timer_remaining_ms(),
            360_000,
            "restart runs the full duration"
        );
        clock.reset_timer(500_100);
        assert!(!clock.timer.running && !clock.timer.finished);
        assert_eq!(clock.timer_remaining_ms(), 360_000);
        // Adjust clamps to one minute at the low end and stays there.
        assert!(clock.adjust_timer(-100, 500_200).is_some());
        assert_eq!(clock.timer.duration_secs(), 60);
        assert!(clock.adjust_timer(-1, 500_300).is_none());
        for _ in 0..100 {
            clock.adjust_timer(10, 500_400);
        }
        assert_eq!(clock.timer.duration_secs(), CLOCK_TIMER_MAX_MINUTES * 60);
        assert!(clock.adjust_timer(1, 500_500).is_none());
        assert!(clock.set_unix(1_797_630_060));
        assert!(!clock.set_unix(1_797_630_060));
    }

    #[test]
    fn preview_state_opens_png_and_steps_zoom() {
        let canvas = glass_render::Canvas::new(64, 40, design_tokens::Color::hex(0x3366CC));
        let bytes = canvas.encode_png().unwrap();
        let path = PathBuf::from("/home/rusty/Pictures/Shot.png");
        let mut preview = PreviewState::open(path, &bytes).unwrap();
        assert_eq!(preview.dimensions(), Some((64, 40)));
        assert_eq!(preview.file_name, "Shot.png");
        assert_eq!(preview.zoom_label(), "Fit");
        assert!(preview.zoom_out().is_none(), "Fit is the lowest zoom step");
        assert_eq!(
            preview.zoom_in().as_deref(),
            Some("RUSTYOS_PREVIEW_ZOOM zoom=100")
        );
        assert_eq!(
            preview.zoom_in().as_deref(),
            Some("RUSTYOS_PREVIEW_ZOOM zoom=200")
        );
        assert!(preview.zoom_in().is_none(), "200% is the top zoom step");
        assert_eq!(
            preview.zoom_out().as_deref(),
            Some("RUSTYOS_PREVIEW_ZOOM zoom=100")
        );
        assert_eq!(
            preview.zoom_out().as_deref(),
            Some("RUSTYOS_PREVIEW_ZOOM zoom=50")
        );
        assert_eq!(
            preview.zoom_out().as_deref(),
            Some("RUSTYOS_PREVIEW_ZOOM zoom=fit")
        );
        assert!(preview.zoom_out().is_none());
        preview.zoom_in();
        assert_eq!(
            preview.reset_zoom().as_deref(),
            Some("RUSTYOS_PREVIEW_ZOOM zoom=fit")
        );
        assert!(preview.reset_zoom().is_none());
        assert!(PreviewState::open(PathBuf::from("bad.png"), b"not a png").is_err());
        assert!(
            PreviewState::open(PathBuf::from("big.png"), &[0u8; PREVIEW_MAX_FILE_BYTES + 1])
                .is_err()
        );
        let mut empty = PreviewState::empty();
        assert!(empty.dimensions().is_none());
        assert!(empty.zoom_in().is_none());
        assert!(empty.reset_zoom().is_none());
    }

    #[test]
    fn reminders_state_saves_loads_toggles_and_deletes() {
        let home = std::env::temp_dir().join(format!(
            "rustyos-reminders-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let mut state = RemindersState::load(&home);
        assert!(state.items.is_empty());
        assert_eq!(state.summary(), "No reminders yet");
        assert!(state.submit_input().is_none());
        assert_eq!(state.status, "Type a reminder first");

        for ch in "Buy milk".chars() {
            assert!(state.push_input(ch));
        }
        let marker = state.submit_input().unwrap();
        assert_eq!(
            marker,
            "RUSTYOS_REMINDER_ADDED saved=true count=1 open=1 done=0"
        );
        assert_eq!(state.input, "");
        let path = home.join(REMINDERS_RELATIVE_PATH);
        assert_eq!(fs::read_to_string(&path).unwrap(), "[ ] Buy milk\n");

        for ch in "Read docs".chars() {
            state.push_input(ch);
        }
        state.submit_input().unwrap();
        let marker = state.toggle(0).unwrap();
        assert!(
            marker.contains("done=true saved=true open=1 done_count=1"),
            "{marker}"
        );
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "[x] Buy milk\n[ ] Read docs\n"
        );

        let mut loaded = RemindersState::load(&home);
        assert_eq!(loaded.items.len(), 2);
        assert!(loaded.items[0].done);
        assert!(!loaded.items[1].done);
        assert_eq!(loaded.summary(), "1 open, 1 done");
        let marker = loaded.delete(1).unwrap();
        assert!(
            marker.contains("saved=true count=1 open=0 done=1"),
            "{marker}"
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "[x] Buy milk\n");

        // Manual edits and unknown prefixes still load as open reminders.
        let parsed = parse_reminders("plain task\n[x] done task\n[ ] open task\n\n");
        assert_eq!(parsed.len(), 3);
        assert_eq!(
            parsed[0],
            ReminderItem {
                text: "plain task".into(),
                done: false
            }
        );
        assert!(parsed[1].done);
        assert_eq!(parsed[2].text, "open task");

        // Overlong input is refused without changing the saved list.
        loaded.input = "x".repeat(REMINDERS_MAX_CHARS + 1);
        assert!(loaded.submit_input().is_none());
        assert_eq!(loaded.status, "Reminder is too long");
        assert_eq!(loaded.items.len(), 1);
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn installer_state_installs_and_confirms_remove() {
        let home = std::env::temp_dir().join(format!(
            "rustyos-installer-state-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(home.join("Downloads")).unwrap();
        let package = home.join("Downloads/Hello-RustyOS-1.0-linux.tar.gz");
        std::fs::write(&package, crate::compat::welcome_package().unwrap()).unwrap();
        let mut state = InstallerState::new(&home);
        assert_eq!(state.tab, InstallerTab::Available);
        assert_eq!(state.packages.len(), 1);
        assert_eq!(state.runtimes.len(), 4);
        assert_eq!(state.runtimes[0].backend, crate::compat::Backend::Native);
        assert!(state.runtimes[0].available);
        let marker = state.install_selected(&home);
        assert!(marker.contains("ok=true"), "{marker}");
        assert!(marker.contains("id=hello-rustyos"), "{marker}");
        assert_eq!(state.tab, InstallerTab::Installed);
        assert_eq!(state.installed.len(), 1);
        assert_eq!(state.selected_installed.as_deref(), Some("hello-rustyos"));
        assert!(state
            .output
            .iter()
            .any(|line| line.contains("Installed Hello RustyOS")));
        let run_marker = state.run_selected(&home);
        assert!(
            run_marker.starts_with("RUSTYOS_INSTALLER_RUN id=hello-rustyos backend=native"),
            "{run_marker}"
        );
        // Remove needs two clicks to confirm.
        assert!(state.remove_selected(&home).is_none());
        assert_eq!(state.confirm_remove.as_deref(), Some("hello-rustyos"));
        let marker = state.remove_selected(&home).expect("confirmed remove");
        assert!(marker.contains("ok=true"), "{marker}");
        assert!(state.installed.is_empty());
        assert!(state.confirm_remove.is_none());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn installer_state_refreshes_and_reinstalls() {
        let home = std::env::temp_dir().join(format!(
            "rustyos-installer-refresh-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(home.join("Downloads")).unwrap();
        let package = home.join("Downloads/Hello-RustyOS-1.0-linux.tar.gz");
        std::fs::write(&package, crate::compat::welcome_package().unwrap()).unwrap();
        let mut state = InstallerState::new(&home);
        assert_eq!(state.packages.len(), 1);
        let first = state.install_selected(&home);
        assert!(first.contains("ok=true"), "{first}");
        assert_eq!(state.tab, InstallerTab::Installed);
        assert_eq!(state.installed.len(), 1);

        // A new package appears after Refresh, and selection stays valid.
        let bad = home.join("Downloads/bad-appimage.appimage");
        std::fs::write(&bad, crate::compat::test_bad_appimage()).unwrap();
        state.refresh_action(&home);
        assert_eq!(state.packages.len(), 2);
        assert_eq!(state.installed.len(), 1);
        assert!(state
            .status
            .contains("Rescanned: 2 package(s), 1 installed app(s)."));
        assert_eq!(state.selected_installed.as_deref(), Some("hello-rustyos"));

        // Installing the same package again replaces it and selects the app.
        state.set_tab(InstallerTab::Available);
        state.select_package(package.clone());
        let again = state.install_selected(&home);
        assert!(again.contains("ok=true"), "{again}");
        assert_eq!(state.installed.len(), 1);
        assert_eq!(state.selected_installed.as_deref(), Some("hello-rustyos"));

        // Removing a package file and refreshing drops it from Available.
        std::fs::remove_file(&bad).unwrap();
        state.refresh_action(&home);
        assert_eq!(state.packages.len(), 1);
        assert_eq!(state.selected_package.as_deref(), Some(package.as_path()));
        assert!(state
            .status
            .contains("Rescanned: 1 package(s), 1 installed app(s)."));
        assert!(state.remove_selected(&home).is_none());
        assert!(state.remove_selected(&home).unwrap().contains("ok=true"));
        assert!(state.installed.is_empty());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn terminal_history_recalls_commands_and_restores_draft() {
        let mut terminal = TerminalState::new();
        terminal.input = "echo one".to_string();
        terminal.submit_input().unwrap();
        terminal.input = "echo two".to_string();
        terminal.submit_input().unwrap();
        terminal.input = "draft".to_string();
        assert!(terminal.history_prev());
        assert_eq!(terminal.input, "echo two");
        assert!(terminal.history_prev());
        assert_eq!(terminal.input, "echo one");
        assert!(terminal.history_prev());
        assert_eq!(terminal.input, "echo one");
        assert!(terminal.history_next());
        assert_eq!(terminal.input, "echo two");
        assert!(terminal.history_next());
        assert_eq!(terminal.input, "draft");
        assert!(!terminal.history_next());
    }

    #[test]
    fn terminal_uses_desktop_home_for_cwd_prompt_and_cd() {
        let home =
            std::env::temp_dir().join(format!("rustyos-terminal-home-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(home.join("Documents")).unwrap();
        let mut terminal = TerminalState::new_at(home.clone());
        assert_eq!(terminal.cwd, home);
        assert_eq!(terminal.prompt(), "rusty@rustyos:~ $ ");
        terminal.input = "cd Documents".to_string();
        assert_eq!(terminal.submit_input().unwrap().1, Some(0));
        assert_eq!(terminal.cwd, home.join("Documents"));
        assert_eq!(terminal.prompt(), "rusty@rustyos:~/Documents $ ");
        terminal.input = "cd ~".to_string();
        assert_eq!(terminal.submit_input().unwrap().1, Some(0));
        assert_eq!(terminal.cwd, home);
        assert_eq!(
            TerminalState::prompt_short(
                Path::new("/home/rusty/Documents"),
                Path::new("/home/rusty")
            ),
            "~/Documents"
        );
        assert_eq!(
            TerminalState::prompt_short(Path::new("/tmp"), Path::new("/home/rusty")),
            "/tmp"
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn notes_support_select_all_copy_cut_and_paste() {
        let mut notes = NotesState::new_empty();
        for ch in "hello".chars() {
            notes.insert_char(ch);
        }
        notes.select_all_text();
        assert!(notes.select_all);
        assert_eq!(notes.copy_selection().as_deref(), Some("hello"));
        notes.paste_text("hi");
        assert_eq!(notes.text(), "hi");
        assert!(!notes.select_all);
        notes.select_all_text();
        assert_eq!(notes.cut_selection().as_deref(), Some("hi"));
        assert_eq!(notes.text(), "");
        notes.paste_text("world");
        assert_eq!(notes.text(), "world");
        assert_eq!(notes.cursor, 5);
        assert!(notes.backspace());
        assert_eq!(notes.text(), "worl");
    }

    #[test]
    fn activity_monitor_parses_proc_samples_and_cpu_delta() {
        let root = std::env::temp_dir().join(format!("rustyos-proc-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("42")).unwrap();
        fs::write(
            root.join("stat"),
            "cpu  100 0 50 850 0 0 0 0 0 0\ncpu0 100 0 50 850 0 0 0 0 0 0\n",
        )
        .unwrap();
        fs::write(
            root.join("meminfo"),
            "MemTotal:       1024000 kB\nMemFree:        100000 kB\nMemAvailable:   512000 kB\n",
        )
        .unwrap();
        fs::write(root.join("loadavg"), "0.50 0.25 0.10 1/10 42\n").unwrap();
        fs::write(root.join("uptime"), "123.45 0.00\n").unwrap();
        fs::write(
            root.join("42/stat"),
            "42 (rustyos-init) S 1 1 1 0 -1 4194560 1 0 0 0 5 2 0 0 20 0 1 0 10 1000 100 0 0 0 0 0 0 0 0 0 0 0 0 17 0 0 0 0 0 0\n",
        )
        .unwrap();
        let mut monitor = MonitorState {
            sample: SystemSample::default(),
            previous_cpu: None,
            status: String::new(),
            refresh_count: 0,
        };
        monitor.refresh_from(&root);
        assert_eq!(monitor.refresh_count, 1);
        assert!(monitor.sample.available);
        assert_eq!(monitor.sample.cpu_busy_percent, None);
        assert_eq!(monitor.sample.mem_total_kb, 1_024_000);
        assert_eq!(monitor.sample.mem_available_kb, 512_000);
        assert_eq!(monitor.sample.memory_used_kb(), 512_000);
        assert!((monitor.sample.load_one - 0.5).abs() < 0.001);
        assert_eq!(monitor.sample.uptime_secs, 123);
        assert_eq!(monitor.sample.process_count, 1);
        assert_eq!(monitor.sample.processes[0].pid, 42);
        assert_eq!(monitor.sample.processes[0].name, "rustyos-init");
        assert_eq!(monitor.sample.processes[0].state, 'S');
        assert_eq!(monitor.sample.processes[0].rss_kb, 400);
        assert_eq!(format_uptime(123), "2m 3s");

        // Next sample: 100 more jiffies total, 50 more idle -> 50% busy.
        fs::write(root.join("stat"), "cpu  150 0 50 900 0 0 0 0 0 0\n").unwrap();
        monitor.refresh_from(&root);
        assert_eq!(monitor.refresh_count, 2);
        assert!((monitor.sample.cpu_busy_percent.unwrap() - 50.0).abs() < 0.01);

        // A missing proc root falls back without panicking.
        monitor.refresh_from(&root.join("missing"));
        assert!(!monitor.sample.available);
        assert!(monitor.sample.processes.is_empty());
        let _ = fs::remove_dir_all(&root);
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
