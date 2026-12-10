#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod auth;
mod config;
mod discovery;
mod sync;

use anyhow::Result;
use config::AppConfig;
use eframe::egui;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use tray_icon::{
    menu::{Menu, MenuEvent, MenuItem},
    TrayIcon, TrayIconBuilder,
};

const APP_NAME: &str = "Melon Sync";

#[derive(Clone)]
enum WorkerEvent {
    Status(String),
    Progress { label: String, fraction: f32 },
    Authenticated { email: String, refresh_token: String },
    AuthRequired(String),
    Error(String),
    SyncFinished(String),
}

struct MelonSyncApp {
    config: AppConfig,
    email: String,
    password: String,
    status: String,
    progress_label: String,
    progress: f32,
    busy: bool,
    show_login: bool,
    session_connected: bool,
    discovered_saves: Vec<discovery::DiscoveredSave>,
    selected_save_key: Option<String>,
    tx: Sender<WorkerEvent>,
    rx: Receiver<WorkerEvent>,
    menu_rx: Receiver<tray_icon::menu::MenuId>,
    _tray: Option<TrayIcon>,
    open_menu_id: tray_icon::menu::MenuId,
    sync_menu_id: tray_icon::menu::MenuId,
    exit_menu_id: tray_icon::menu::MenuId,
}

impl MelonSyncApp {
    fn new(cc: &eframe::CreationContext<'_>, start_hidden: bool) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        let mut config = AppConfig::load().unwrap_or_default();
        let (resolved_root, discovered_saves) = match config.data_directory.as_ref() {
            Some(path) => discovery::discover(path)
                .unwrap_or_else(|_| (path.clone(), Vec::new())),
            None => (PathBuf::new(), Vec::new()),
        };
        if !resolved_root.as_os_str().is_empty() {
            config.data_directory = Some(resolved_root);
        }
        let selected_save_key = discovered_saves.iter()
            .find(|save| save.save_data_id == config.save_data_id
                && save.title_id == config.title_id
                && save.profile_id == config.profile_id)
            .map(|save| save.key.clone());
        let (tx, rx) = mpsc::channel();
        let (menu_tx, menu_rx) = mpsc::channel();
        let (tray, open_id, sync_id, exit_id) =
            build_tray(menu_tx).expect("Failed to create system tray");
        let mut app = Self {
            email: config.email.clone().unwrap_or_default(),
            password: String::new(),
            status: "Запуск".into(),
            progress_label: "Ожидание".into(),
            progress: 0.0,
            busy: false,
            show_login: config.email.is_none(),
            session_connected: false,
            discovered_saves,
            selected_save_key,
            config,
            tx,
            rx,
            menu_rx,
            open_menu_id: open_id,
            sync_menu_id: sync_id,
            exit_menu_id: exit_id,
            _tray: Some(tray),
        };
        if start_hidden {
            cc.egui_ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }
        if app.config.start_with_windows {
            let _ = config::set_auto_start(true);
        }
        app.restore_session();
        app
    }

    fn restore_session(&mut self) {
        let tx = self.tx.clone();
        let had_saved_email = self.config.email.is_some();
        thread::spawn(move || {
            match auth::restore_session() {
                Ok(Some(session)) => {
                    let _ = tx.send(WorkerEvent::Authenticated {
                        email: session.email(),
                        refresh_token: session.refresh_token,
                    });
                    let _ = tx.send(WorkerEvent::Status("Аккаунт подключён".into()));
                }
                Ok(None) => {
                    if had_saved_email {
                        let _ = tx.send(WorkerEvent::AuthRequired(
                            "Сохранённая сессия не найдена. Войдите по паролю.".into(),
                        ));
                    }
                }
                Err(error) => {
                    let _ = tx.send(WorkerEvent::AuthRequired(error.to_string()));
                }
            }
        });
    }

    fn sign_in(&mut self) {
        let email = self.email.trim().to_owned();
        let password = self.password.clone();
        if email.is_empty() || password.is_empty() {
            self.status = "Введите почту и пароль".into();
            return;
        }
        self.busy = true;
        self.status = "Выполняется вход…".into();
        let tx = self.tx.clone();
        thread::spawn(move || match auth::sign_in_with_password(&email, &password) {
            Ok(session) => {
                let _ = tx.send(WorkerEvent::Authenticated {
                    email: session.email(),
                    refresh_token: session.refresh_token,
                });
            }
            Err(error) => {
                let _ = tx.send(WorkerEvent::Error(error.to_string()));
            }
        });
    }

    fn sign_up(&mut self) {
        let email = self.email.trim().to_owned();
        let password = self.password.clone();
        if email.is_empty() || password.is_empty() {
            self.status = "Введите почту и пароль для регистрации".into();
            return;
        }
        if password.chars().count() < 6 {
            self.status = "Пароль должен содержать минимум 6 символов".into();
            return;
        }
        self.busy = true;
        self.status = "Создаём аккаунт…".into();
        let tx = self.tx.clone();
        thread::spawn(move || match auth::sign_up_with_password(&email, &password) {
            Ok(Some(session)) => {
                let _ = tx.send(WorkerEvent::Authenticated {
                    email: session.email(),
                    refresh_token: session.refresh_token,
                });
            }
            Ok(None) => {
                let _ = tx.send(WorkerEvent::AuthRequired(
                    "Аккаунт создан, но Supabase не выдал сессию. Для входа сразу по паролю отключите Confirm Email в настройках Auth проекта.".into(),
                ));
            }
            Err(error) => {
                let _ = tx.send(WorkerEvent::Error(error.to_string()));
            }
        });
    }


    fn launch_and_sync(&mut self) {
        if self.busy { return; }
        if !self.session_connected {
            self.status = "Сначала войдите в аккаунт".into();
            return;
        }
        if let Err(error) = self.config.save() {
            self.status = format!("Не удалось сохранить настройки: {error}");
            return;
        }
        let config = self.config.clone();
        let tx = self.tx.clone();
        self.busy = true;
        self.progress = 0.0;
        self.progress_label = "Проверка облачного сохранения".into();
        self.status = "Подготовка запуска Ryujinx".into();
        thread::spawn(move || {
            match sync::launch_with_sync(&config, &tx) {
                Ok(message) => { let _ = tx.send(WorkerEvent::SyncFinished(message)); }
                Err(error) => { let _ = tx.send(WorkerEvent::Error(error.to_string())); }
            }
        });
    }

    fn process_events(&mut self) {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                WorkerEvent::Status(value) => {
                    self.status = value;
                }
                WorkerEvent::Progress { label, fraction } => {
                    self.progress_label = label;
                    self.progress = fraction.clamp(0.0, 1.0);
                }
                WorkerEvent::AuthRequired(message) => {
                    self.session_connected = false;
                    self.show_login = true;
                    self.busy = false;
                    self.status = message;
                }
                WorkerEvent::Authenticated { email, refresh_token } => {
                    self.session_connected = true;
                    self.email = email.clone();
                    self.password.clear();
                    self.config.email = Some(email);
                    self.show_login = false;
                    self.busy = false;
                    if let Err(error) = auth::store_refresh_token(&refresh_token) {
                        self.session_connected = false;
                        self.show_login = true;
                        self.status = format!("Не удалось сохранить вход: {error}");
                    } else {
                        let _ = self.config.save();
                        self.status = "Аккаунт подключён".into();
                    }
                }
                WorkerEvent::Error(error) => {
                    if let Ok(updated) = AppConfig::load() { self.config = updated; }
                    // The in-memory header can remain "connected" after the
                    // persisted Windows Credential Manager session disappears.
                    // Treat a missing/expired session as an auth state transition,
                    // not as an ordinary sync error.
                    let auth_required = error.contains("Not signed in to Melon Sync")
                        || error.contains("Сессия истекла");
                    if auth_required {
                        self.session_connected = false;
                        self.show_login = true;
                    }
                    self.status = format!("Ошибка: {error}");
                    self.busy = false;
                }
                WorkerEvent::SyncFinished(message) => {
                    if let Ok(updated) = AppConfig::load() { self.config = updated; }
                    self.status = message;
                    self.busy = false;
                    self.progress = 1.0;
                }
            }
        }
    }

    fn choose_path(&mut self) {
        let selected = rfd::FileDialog::new()
            .set_title("Выберите корневую папку данных Ryujinx (содержит bis и system)")
            .pick_folder();
        if let Some(path) = selected {
            match discovery::discover(&path) {
                Ok((root, saves)) => {
                    self.config.data_directory = Some(root.clone());
                    self.discovered_saves = saves;
                    if self.config.ryujinx_exe.as_ref().is_none_or(|path| !path.is_file()) {
                        self.config.ryujinx_exe = discovery::find_ryujinx_exe(&root);
                    }
                    self.selected_save_key = None;
                    if self.discovered_saves.is_empty() {
                        self.config.save_directory = None;
                        self.status = "Индекс найден, но сохранений игр не обнаружено. Запустите игры в Ryujinx и обновите список.".into();
                        let _ = self.config.save();
                    } else {
                        self.select_save(0);
                    }
                }
                Err(error) => {
                    self.status = format!("Не удалось прочитать данные Ryujinx: {error}");
                }
            }
        }
    }

    fn choose_exe(&mut self) {
        let selected = rfd::FileDialog::new()
            .set_title("Выберите исполняемый файл Ryujinx.exe")
            .add_filter("Ryujinx executable", &["exe"])
            .set_file_name("Ryujinx.exe")
            .pick_file();

        if let Some(path) = selected {
            let is_ryujinx = path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.eq_ignore_ascii_case("Ryujinx.exe"));
            if !is_ryujinx || !path.is_file() {
                self.status = "Выберите именно файл Ryujinx.exe".into();
                return;
            }
            self.config.ryujinx_exe = Some(path);
            match self.config.save() {
                Ok(()) => self.status = "Путь к Ryujinx.exe сохранён".into(),
                Err(error) => self.status = format!("Не удалось сохранить путь: {error}"),
            }
        }
    }

    fn refresh_saves(&mut self) {
        let Some(path) = self.config.data_directory.clone() else {
            self.status = "Сначала укажите папку данных Ryujinx".into();
            return;
        };
        match discovery::discover(&path) {
            Ok((root, saves)) => {
                self.config.data_directory = Some(root.clone());
                if self.config.ryujinx_exe.as_ref().is_none_or(|path| !path.is_file()) {
                    self.config.ryujinx_exe = discovery::find_ryujinx_exe(&root);
                }
                self.discovered_saves = saves;
                if let Some(index) = self.discovered_saves.iter().position(|save|
                    Some(save.key.as_str()) == self.selected_save_key.as_deref()) {
                    self.select_save(index);
                } else if !self.discovered_saves.is_empty() {
                    self.select_save(0);
                } else {
                    self.selected_save_key = None;
                    self.config.save_directory = None;
                    self.status = "Сохранения не найдены".into();
                    let _ = self.config.save();
                }
            }
            Err(error) => self.status = format!("Ошибка сканирования: {error}"),
        }
    }

    fn select_save(&mut self, index: usize) {
        let Some(save) = self.discovered_saves.get(index).cloned() else { return };
        self.config.title_id = save.title_id;
        self.config.save_data_id = save.save_data_id;
        self.config.profile_id = save.profile_id;
        self.config.save_directory = Some(save.save_path);
        if self.config.ryujinx_exe.as_ref().is_none_or(|path| !path.is_file()) {
            if let Some(root) = self.config.data_directory.as_ref() {
                self.config.ryujinx_exe = discovery::find_ryujinx_exe(root);
            }
        }
        self.selected_save_key = Some(save.key);
        match self.config.save() {
            Ok(()) => self.status = format!("Выбрано сохранение: {} · {}", save.game_title, save.profile_name),
            Err(error) => self.status = format!("Не удалось сохранить выбор: {error}"),
        }
    }

    fn show_path_settings(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new("Папка Ryujinx и найденные сохранения")
            .default_open(true)
            .show(ui, |ui| {
                ui.label("Корневая папка данных Ryujinx");
                ui.horizontal(|ui| {
                    ui.label(self.config.data_directory.as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| "Не выбрана".into()));
                    if ui.button("Выбрать папку…").clicked() {
                        self.choose_path();
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(format!("Найдено сохранений: {}", self.discovered_saves.len()));
                    if ui.button("Обновить список").clicked() {
                        self.refresh_saves();
                    }
                });
                ui.separator();

                let saves = self.discovered_saves.clone();
                if saves.is_empty() {
                    ui.label("Пока нет найденных сохранений. Выберите папку Ryujinx и убедитесь, что в ней есть bis и system.");
                } else {
                    for (index, save) in saves.iter().enumerate() {
                        let selected = self.selected_save_key.as_deref() == Some(save.key.as_str());
                        let label = format!("{}  ·  {}  ·  {}", save.game_title, save.profile_name, save.save_data_id);
                        if ui.selectable_label(selected, label).clicked() {
                            self.select_save(index);
                        }
                    }
                }

                ui.separator();
                ui.label("Исполняемый файл эмулятора");
                ui.horizontal(|ui| {
                    ui.label(self.config.ryujinx_exe.as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| "Ryujinx.exe не выбран".into()));
                    if ui.button("Выбрать Ryujinx.exe…").clicked() {
                        self.choose_exe();
                    }
                });
                ui.small("Если автоматический поиск не нашёл эмулятор, выберите Ryujinx.exe вручную. Этот путь сохраняется отдельно от папки данных.");
                ui.small("Программа читает системный индекс Ryujinx и Profiles.json. Title ID, SaveDataId и Profile ID вручную вводить не нужно.");
            });
    }
}

impl eframe::App for MelonSyncApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.process_events();

        if ctx.input(|input| input.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }

        while let Ok(id) = self.menu_rx.try_recv() {
            if id == self.open_menu_id {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            } else if id == self.sync_menu_id {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                self.launch_and_sync();
            } else if id == self.exit_menu_id {
                // Exit always terminates the companion. If Ryujinx is currently open,
                // the post-game upload will not run; the emulator itself is not killed.
                std::process::exit(0);
            }
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading("☁ Melon Sync");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let connected = self.session_connected;
                    ui.colored_label(
                        if connected { egui::Color32::LIGHT_GREEN } else { egui::Color32::YELLOW },
                        if connected { "● Подключено" } else { "● Не выполнен вход" },
                    );
                });
            });
            ui.separator();

            if self.show_login {
                ui.heading("Вход или регистрация");
                ui.label("Используйте почту и пароль от аккаунта MeloNX.");
                ui.add(egui::TextEdit::singleline(&mut self.email).hint_text("Электронная почта"));
                ui.add(
                    egui::TextEdit::singleline(&mut self.password)
                        .password(true)
                        .hint_text("Пароль"),
                );
                ui.horizontal(|ui| {
                    ui.add_enabled_ui(!self.busy, |ui| {
                        if ui.button("Войти").clicked() { self.sign_in(); }
                        if ui.button("Создать аккаунт").clicked() { self.sign_up(); }
                    });
                });
                ui.small("Для входа и регистрации используются только почта и пароль. Сессия сохраняется в Windows Credential Manager.");
            } else {
                ui.horizontal(|ui| {
                    ui.label(format!("Аккаунт: {}", self.config.email.as_deref().unwrap_or("—")));
                    if ui.button("Выйти из аккаунта").clicked() {
                        let _ = auth::logout();
                        self.config.email = None;
                        self.session_connected = false;
                        let _ = self.config.save();
                        self.show_login = true;
                        self.status = "Выполнен выход из аккаунта".into();
                    }
                });
            }

            self.show_path_settings(ui);
            ui.separator();

            if self.session_connected {
                ui.heading("Состояние синхронизации");
                ui.label(&self.status);
                ui.label(&self.progress_label);
                ui.add(egui::ProgressBar::new(self.progress).show_percentage());
                ui.add_enabled_ui(!self.busy, |ui| {
                    if ui.button("▶ Проверить облако и запустить Ryujinx").clicked() {
                        self.launch_and_sync();
                    }
                });
                ui.small("Для загрузки облачного сохранения до запуска запускайте Ryujinx этой кнопкой.");
            } else {
                ui.label(&self.status);
                ui.label("После входа появятся управление синхронизацией и запуск Ryujinx.");
            }

            ui.separator();
            ui.horizontal(|ui| {
                let mut enabled = self.config.start_with_windows;
                if ui.checkbox(&mut enabled, "Запускать вместе с Windows").changed() {
                    self.config.start_with_windows = enabled;
                    let result = config::set_auto_start(enabled);
                    let _ = self.config.save();
                    if let Err(error) = result { self.status = error.to_string(); }
                }
                if ui.button("Свернуть в трей").clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                }
            });
            ui.small("Закрытие окна сворачивает программу в трей. Для полного завершения нажмите правой кнопкой по значку → Выход.");
        });

        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
}

fn build_tray(
    menu_tx: Sender<tray_icon::menu::MenuId>,
) -> Result<(TrayIcon, tray_icon::menu::MenuId, tray_icon::menu::MenuId, tray_icon::menu::MenuId)> {
    let menu = Menu::new();
    let open = MenuItem::new("Открыть Melon Sync", true, None);
    let sync_item = MenuItem::new("Проверить и запустить Ryujinx", true, None);
    let exit = MenuItem::new("Выход", true, None);
    let open_id = open.id().clone();
    let sync_id = sync_item.id().clone();
    let exit_id = exit.id().clone();
    menu.append(&open)?;
    menu.append(&sync_item)?;
    menu.append(&exit)?;

    // The callback is dispatched by tray-icon's native event loop. Forward events
    // into the egui update loop instead of relying on polling its global receiver.
    MenuEvent::set_event_handler(Some(Box::new(move |event: MenuEvent| {
        let _ = menu_tx.send(event.id);
    })));

    let rgba = vec![48u8, 156, 112, 255].repeat(16 * 16);
    let icon = tray_icon::Icon::from_rgba(rgba, 16, 16)?;
    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip(APP_NAME)
        .with_icon(icon)
        .build()?;
    Ok((tray, open_id, sync_id, exit_id))
}

fn main() -> Result<()> {
    let start_hidden = std::env::args().any(|arg| arg == "--background");
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([620.0, 720.0])
            .with_min_inner_size([560.0, 620.0])
            .with_title(APP_NAME)
            .with_visible(!start_hidden),
        ..Default::default()
    };
    eframe::run_native(
        APP_NAME,
        options,
        Box::new(|cc| Ok(Box::new(MelonSyncApp::new(cc, start_hidden)))),
    )
    .map_err(|error| anyhow::anyhow!("{error}"))?;
    Ok(())
}

#[allow(dead_code)]
fn _path_to_string(path: &Option<PathBuf>) -> String {
    path.as_ref().map(|p| p.display().to_string()).unwrap_or_default()
}
