#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod auth;
mod config;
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
    email_link: String,
    status: String,
    progress_label: String,
    progress: f32,
    busy: bool,
    show_login: bool,
    session_connected: bool,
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
        let config = AppConfig::load().unwrap_or_default();
        let (tx, rx) = mpsc::channel();
        let (menu_tx, menu_rx) = mpsc::channel();
        let (tray, open_id, sync_id, exit_id) =
            build_tray(menu_tx).expect("Failed to create system tray");
        let mut app = Self {
            email: config.email.clone().unwrap_or_default(),
            password: String::new(),
            email_link: String::new(),
            status: "Запуск".into(),
            progress_label: "Ожидание".into(),
            progress: 0.0,
            busy: false,
            show_login: config.email.is_none(),
            session_connected: false,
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
                let _ = tx.send(WorkerEvent::Status(
                    "Аккаунт создан. Подтвердите адрес по ссылке в письме Supabase, затем нажмите «Войти».".into(),
                ));
            }
            Err(error) => {
                let _ = tx.send(WorkerEvent::Error(error.to_string()));
            }
        });
    }


    fn send_magic_link(&mut self) {
        let email = self.email.trim().to_owned();
        if email.is_empty() {
            self.status = "Сначала введите почту".into();
            return;
        }
        self.busy = true;
        self.status = "Отправляем ссылку для входа…".into();
        let tx = self.tx.clone();
        thread::spawn(move || match auth::request_magic_link(&email) {
            Ok(()) => {
                let _ = tx.send(WorkerEvent::Status(
                    "Письмо отправлено. В письме выберите «Копировать адрес ссылки» и вставьте ссылку ниже.".into(),
                ));
            }
            Err(error) => {
                let _ = tx.send(WorkerEvent::Error(error.to_string()));
            }
        });
    }

    fn verify_magic_link(&mut self) {
        let email = self.email.trim().to_owned();
        let link = self.email_link.trim().to_owned();
        if email.is_empty() || link.is_empty() {
            self.status = "Введите почту и ссылку из письма".into();
            return;
        }
        self.busy = true;
        self.status = "Проверяем ссылку…".into();
        let tx = self.tx.clone();
        thread::spawn(move || match auth::verify_email_link(&email, &link) {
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
                    self.busy = false;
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

    fn choose_path(&mut self, exe: bool) {
        let selected = if exe {
            rfd::FileDialog::new()
                .set_title("Выберите Ryujinx.exe")
                .add_filter("Исполняемый файл", &["exe"])
                .pick_file()
        } else {
            rfd::FileDialog::new()
                .set_title("Выберите папку сохранений Ryujinx")
                .pick_folder()
        };
        if let Some(path) = selected {
            if exe { self.config.ryujinx_exe = Some(path); }
            else { self.config.save_directory = Some(path); }
            match self.config.save() {
                Ok(()) => self.status = "Путь сохранён".into(),
                Err(error) => self.status = format!("Не удалось сохранить путь: {error}"),
            }
        }
    }

    fn show_path_settings(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new("Пути и параметры синхронизации").default_open(true).show(ui, |ui| {
            ui.label("Путь к Ryujinx.exe");
            ui.horizontal(|ui| {
                ui.label(self.config.ryujinx_exe.as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "Не выбран".into()));
                if ui.button("Выбрать файл…").clicked() { self.choose_path(true); }
            });
            ui.separator();
            ui.label("Папка сохранений Ryujinx");
            ui.horizontal(|ui| {
                ui.label(self.config.save_directory.as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "Не выбрана".into()));
                if ui.button("Выбрать папку…").clicked() { self.choose_path(false); }
            });
            ui.separator();
            ui.label("Title ID (16 hex)");
            ui.text_edit_singleline(&mut self.config.title_id);
            ui.label("SaveDataId (16 hex)");
            ui.text_edit_singleline(&mut self.config.save_data_id);
            ui.label("Profile ID — идентификатор профиля");
            ui.text_edit_singleline(&mut self.config.profile_id);
            if ui.button("Сохранить настройки").clicked() {
                match self.config.save() {
                    Ok(()) => self.status = "Настройки сохранены".into(),
                    Err(error) => self.status = error.to_string(),
                }
            }
            ui.small("MeloNX работает на iPhone/iPad: выбирать его .ipa или путь установки на Windows не нужно. Здесь указывается папка сохранений Ryujinx.");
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
                ui.small("При регистрации Supabase пришлёт ссылку подтверждения. После подтверждения войдите с тем же паролем.");
                ui.separator();
                ui.heading("Вход по ссылке из письма");
                ui.add_enabled_ui(!self.busy, |ui| {
                    if ui.button("Отправить ссылку для входа").clicked() { self.send_magic_link(); }
                });
                ui.label("Если у вашего аккаунта MeloNX ещё нет пароля, используйте вход по ссылке:");
                ui.add(egui::TextEdit::singleline(&mut self.email_link)
                    .desired_width(f32::INFINITY)
                    .hint_text("Вставьте полную ссылку из письма Supabase"));
                ui.add_enabled_ui(!self.busy, |ui| {
                    if ui.button("Подтвердить ссылку и войти").clicked() { self.verify_magic_link(); }
                });
                ui.small("В почте нажмите правой кнопкой на ссылку подтверждения и выберите «Копировать адрес ссылки». Не открывайте её до вставки сюда.");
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
