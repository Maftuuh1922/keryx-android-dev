//! Native device manager. No web view, no Android guest embedded in the manager.
mod backend;
mod gtk;

use backend::{Overview, Paths, Plan, Update, ACCEL_GUIDE, CLI_GUIDE, SDK_GUIDE};
use gtk::*;
use std::{
    cell::{Cell, RefCell},
    ptr::null_mut,
    sync::mpsc::{self, Receiver, Sender},
};

const CSS: &str = r#"
window, scrolledwindow, viewport { background:#10151d; color:#ecf2fa; }
.android-root { background:#10151d; color:#ecf2fa; }
.eyebrow { color:#9deed1; font-size:11px; font-weight:700; letter-spacing:2px; }
.title { color:#f4f7fb; font-size:30px; font-weight:800; }
.subtitle { color:#a4b1c2; font-size:13px; }
.card { background:#1a222f; border:1px solid #293648; border-radius:15px; padding:16px; }
.section { color:#ecf2fa; font-size:17px; font-weight:700; }
.small { color:#aebbd0; font-size:12px; }
.logline { color:#c5d3e7; font-family:monospace; font-size:11px; }
button { background-image:none; background-color:#283547; color:#edf3fc; border:none; border-radius:8px; padding:6px 12px; font-weight:700; }
button:hover { background-color:#334660; }
button:disabled { background-color:#202a39; color:#7e91a9; }
button.primary { background-color:#9deed1; color:#142c29; }
button.primary:hover { background-color:#b8f6df; }
button.primary:disabled { background-color:#284046; color:#90acae; }
entry { background:#101a26; border:1px solid #33485e; border-radius:7px; color:#ecf2fa; padding:4px 9px; }
entry:focus { border-color:#9deed1; }
checkbutton { color:#dfe8f8; }
check { background:#182333; border-radius:4px; color:#142721; border:1px solid #5c7087; }
check:checked { background:#9deed1; }
button:link, button:visited { color:#9deed1; background:none; padding:4px 8px; }
"#;

struct Ui {
    dev: Widget,
    dev_note: Widget,
    refresh: Widget,
    start: Widget,
    stop: Widget,
    lite: Widget,
    profile: Widget,
    image: Widget,
    name: Widget,
    review: Widget,
    create: Widget,
    plan_note: Widget,
    sdk_note: Widget,
    status: Widget,
    spinner: Widget,
    channels: (Sender<Update>, Receiver<Update>),
    paths: Result<Paths, String>,
    overview: RefCell<Option<Overview>>,
    mode: Cell<Work>,
    plan: RefCell<Option<Plan>>,
    last_created: RefCell<Option<String>>,
    emulator: RefCell<Option<Sender<()>>>,
    closing: Cell<bool>,
}
#[derive(PartialEq, Eq, Copy, Clone)]
enum Work {
    Idle,
    Inspect,
    Review,
    Create,
    Launch,
    Stopping,
}

impl Ui {
    unsafe fn enabled(&self) {
        let idle = self.mode.get() == Work::Idle;
        let ready = self.paths.is_ok();
        let can_create = self
            .overview
            .borrow()
            .as_ref()
            .is_some_and(|o| o.can_create);
        let selected = gtk_combo_box_get_active(self.dev) >= 0;
        gtk_widget_set_sensitive(self.refresh, (idle && ready) as i32);
        gtk_widget_set_sensitive(
            self.start,
            (idle && selected && self.emulator.borrow().is_none()) as i32,
        );
        gtk_widget_set_sensitive(self.stop, (idle && self.emulator.borrow().is_some()) as i32);
        gtk_widget_set_sensitive(self.review, (idle && can_create) as i32);
        gtk_widget_set_sensitive(self.create, (idle && self.plan.borrow().is_some()) as i32);
        for w in [self.profile, self.image, self.name, self.dev, self.lite] {
            gtk_widget_set_sensitive(w, idle as i32);
        }
        if idle {
            gtk_spinner_stop(self.spinner);
        } else {
            gtk_spinner_start(self.spinner);
        }
    }
    unsafe fn status(&self, value: &str) {
        text(self.status, value);
    }
    unsafe fn set_mode(&self, mode: Work) {
        self.mode.set(mode);
        self.enabled();
    }
    unsafe fn inspect(&self) {
        if let Ok(paths) = &self.paths {
            self.set_mode(Work::Inspect);
            self.status("Sedang membaca Android SDK dan AVD …");
            backend::inspect(paths.clone(), self.channels.0.clone());
        } else if let Err(e) = &self.paths {
            self.status(e);
        }
    }
    unsafe fn reset_plan(&self) {
        self.plan.replace(None);
        text(
            self.plan_note,
            "Belum ada unduhan. Tinjau versi Android dan paket sebelum membuat AVD.",
        );
        self.enabled();
    }
    unsafe fn apply(&self, update: Update) {
        match update {
            Update::Overview(info) => {
                let previous = selected(self.dev);
                let created = self.last_created.borrow_mut().take();
                gtk_combo_box_text_remove_all(self.dev);
                for name in &info.names {
                    gtk_combo_box_text_append_text(self.dev, c(name).as_ptr());
                }
                let requested = created.as_ref().or(previous.as_ref());
                let index = requested
                    .and_then(|v| info.names.iter().position(|n| n == v))
                    .unwrap_or(0);
                if !info.names.is_empty() {
                    gtk_combo_box_set_active(self.dev, index as i32);
                }
                let note = if info.names.is_empty() {
                    "Belum ada AVD. Buat perangkat virtual baru di bawah.".into()
                } else {
                    format!("{} perangkat ditemukan. Mulai Android untuk membuka jendela emulator asli.",info.names.len())
                };
                text(self.dev_note, &note);
                let kvm = match info.kvm.as_str() {
                    "ready" => "KVM tersedia",
                    "missing" => {
                        "KVM tidak tersedia; AVD bisa dibuat, tetapi boot x86-64 memerlukan KVM"
                    }
                    "denied" => "Akses KVM ditolak; periksa izin /dev/kvm",
                    _ => "KVM belum diperiksa",
                };
                let sdk = if info.can_create {
                    format!("SDK ditemukan · {kvm}")
                } else {
                    info.sdk.clone()
                };
                text(self.sdk_note, &sdk);
                self.overview.replace(Some(info));
                if let Some(name) = created {
                    self.status(&format!(
                        "AVD {name} siap. Klik Mulai Android untuk membuka emulator."
                    ));
                } else {
                    self.status(
                        "Pemeriksaan selesai. Pilih perangkat atau tinjau pembuatan AVD baru.",
                    );
                }
                self.set_mode(Work::Idle);
            }
            Update::Plan(p) => {
                gtk_entry_set_text(self.name, c(&p.name).as_ptr());
                let dl = if p.downloads == 0 {
                    "Tidak ada paket yang perlu diunduh.".into()
                } else {
                    format!("{} paket perlu diunduh dari Android SDK.", p.downloads)
                };
                let services = if p.image == "play" {
                    "Google Play"
                } else {
                    "AOSP"
                };
                text(
                    self.plan_note,
                    &format!("API {} · {services} · x86-64\n{}\n{dl}", p.api, p.package),
                );
                self.plan.replace(Some(p));
                self.status(
                    "Periksa pilihan dan nama, lalu klik Buat perangkat untuk menyetujui tindakan.",
                );
                self.set_mode(Work::Idle);
            }
            Update::Created(n) => {
                self.last_created.replace(Some(n));
                self.reset_plan();
                self.inspect();
            }
            Update::Status(s) => self.status(&s),
            Update::Error(err) => {
                self.set_mode(Work::Idle);
                self.status(&err);
            }
            Update::EmulatorStarted(pid) => {
                self.set_mode(Work::Idle);
                self.status(&format!(
                    "Proses emulator berjalan (PID {pid}). Tunggu jendela dan layar Android."
                ));
            }
            Update::EmulatorExited(note) => {
                self.emulator.replace(None);
                if matches!(self.mode.get(), Work::Launch | Work::Stopping | Work::Idle) {
                    self.set_mode(Work::Idle);
                    self.status(&note);
                } else {
                    self.enabled();
                }
            }
            Update::StopFailed => {
                self.set_mode(Work::Idle);
                self.status("Permintaan berhenti gagal. Tutup jendela emulator.");
            }
            Update::StopRequested => {
                self.status("Permintaan berhenti dikirim ke emulator yang dibuka aplikasi ini.")
            }
        }
    }
}
unsafe fn ui<'a>(data: Widget) -> &'a Ui {
    &*(data as *const Ui)
}
unsafe extern "C" fn refresh(_: Widget, data: Widget) {
    ui(data).inspect();
}
unsafe extern "C" fn changed(_: Widget, data: Widget) {
    ui(data).reset_plan();
}
unsafe extern "C" fn selected_device(_: Widget, data: Widget) {
    let u = ui(data);
    if let Some(n) = selected(u.dev) {
        gtk_toggle_button_set_active(u.lite, n.starts_with("Keryx_Lite_") as i32);
    }
    u.enabled();
}
unsafe extern "C" fn review(_: Widget, data: Widget) {
    let u = ui(data);
    if let Ok(p) = &u.paths {
        u.reset_plan();
        let profile = if gtk_combo_box_get_active(u.profile) == 1 {
            "latest"
        } else {
            "lite"
        };
        let image = if gtk_combo_box_get_active(u.image) == 1 {
            "aosp"
        } else {
            "play"
        };
        u.set_mode(Work::Review);
        u.status("Sedang membaca katalog SDK resmi. Belum ada paket yang dipasang …");
        backend::plan(p.clone(), u.channels.0.clone(), profile, image);
    }
}
unsafe extern "C" fn create(_: Widget, data: Widget) {
    let u = ui(data);
    if let (Ok(paths), Some(p)) = (&u.paths, u.plan.borrow().clone()) {
        let name = entry_text(u.name);
        if !backend::valid_name(&name) {
            u.status("Nama harus dimulai huruf/angka. Gunakan maksimal 64 karakter: huruf, angka, titik, -, atau _.");
            return;
        }
        u.set_mode(Work::Create);
        u.status("Sedang menyiapkan dan membuat AVD. Ini dapat memakan waktu …");
        backend::create(paths.clone(), u.channels.0.clone(), p, name);
    }
}
unsafe extern "C" fn start(_: Widget, data: Widget) {
    let u = ui(data);
    if let (Ok(paths), Some(name)) = (&u.paths, selected(u.dev)) {
        if u.emulator.borrow().is_some() {
            return;
        }
        if u.overview
            .borrow()
            .as_ref()
            .is_some_and(|o| matches!(o.kvm.as_str(), "missing" | "denied"))
        {
            u.status("Emulator x86-64 tidak bisa boot tanpa akses KVM. Buka panduan KVM di bawah untuk memeriksa perangkat.");
            return;
        }
        let (tx, rx) = mpsc::channel();
        u.emulator.replace(Some(tx));
        u.set_mode(Work::Launch);
        u.status("Menyiapkan jendela Android …");
        backend::launch(
            paths.clone(),
            u.channels.0.clone(),
            name,
            gtk_toggle_button_get_active(u.lite) != 0,
            rx,
        );
    }
}
unsafe extern "C" fn stop(_: Widget, data: Widget) {
    let u = ui(data);
    let sent = u
        .emulator
        .borrow()
        .as_ref()
        .is_some_and(|s| s.send(()).is_ok());
    if sent {
        u.set_mode(Work::Stopping);
        u.status("Menghentikan emulator yang dibuka aplikasi ini …");
    }
}
unsafe extern "C" fn tick(data: Widget) -> Bool {
    let u = ui(data);
    if u.closing.get() {
        return 0;
    }
    for _ in 0..40 {
        match u.channels.1.try_recv() {
            Ok(s) => u.apply(s),
            Err(_) => break,
        }
    }
    1
}
unsafe extern "C" fn delete_event(_: Widget, _: Widget, data: Widget) -> Bool {
    let u = ui(data);
    if u.mode.get() == Work::Create {
        u.status("Pembuatan AVD sedang berjalan. Tunggu sebelum menutup aplikasi.");
        1
    } else {
        0
    }
}
unsafe extern "C" fn close(_: Widget, data: Widget) {
    ui(data).closing.set(true);
    gtk_main_quit();
}
unsafe fn row(parent: Widget) -> Widget {
    let r = gtk_box_new(HORIZONTAL, 8);
    add(parent, r, false);
    r
}
unsafe fn box_card(parent: Widget) -> Widget {
    let card = gtk_box_new(VERTICAL, 9);
    style(card, "card");
    add(parent, card, false);
    card
}
unsafe fn run_ui() {
    let w = gtk_window_new(0);
    gtk_window_set_title(w, c("Android Agent for Linux").as_ptr());
    gtk_window_set_icon_name(w, c("io.github.Maftuuh1922.AndroidAgentLinux").as_ptr());
    gtk_window_set_default_size(w, 780, 708);
    gtk_window_set_position(w, 1);
    css(CSS);
    let scrolled = gtk_scrolled_window_new(null_mut(), null_mut());
    gtk_scrolled_window_set_policy(scrolled, 2, 1);
    gtk_container_add(w, scrolled);
    let app = gtk_box_new(VERTICAL, 13);
    gtk_container_add(scrolled, app);
    style(app, "android-root");
    margin(app, 22);
    let header = gtk_box_new(VERTICAL, 3);
    add(app, header, false);
    add(header, label("ANDROID AGENT  •  LINUX", "eyebrow"), false);
    add(header, label("Pengelola perangkat Android", "title"), false);
    add(
        header,
        label(
            "Siapkan AVD dan buka Android dari desktop, tanpa menjalankan Android Studio.",
            "subtitle",
        ),
        false,
    );

    let device = box_card(app);
    add(device, label("01  Perangkat virtual", "section"), false);
    let dev_note = label("Mencari AVD dari Android SDK …", "small");
    add(device, dev_note, false);
    let dev_row = row(device);
    let dev = combo(&[]);
    gtk_widget_set_hexpand(dev, 1);
    add(dev_row, dev, true);
    let refresh_btn = button("Segarkan");
    add(dev_row, refresh_btn, false);
    let actions = row(device);
    let start_btn = button("Mulai Android");
    style(start_btn, "primary");
    add(actions, start_btn, false);
    let stop_btn = button("Hentikan");
    add(actions, stop_btn, false);
    let lite = gtk_check_button_new_with_label(c("Alokasi Lite saat menjalankan").as_ptr());
    add(actions, lite, false);

    let setup = box_card(app);
    add(setup, label("02  Buat perangkat", "section"), false);
    add(
        setup,
        label(
            "Pilih versi dan image. Paket hanya diunduh setelah dikonfirmasi.",
            "small",
        ),
        false,
    );
    let fields = row(setup);
    let profile = combo(&["Lite · perangkat ringan", "Terbaru · API stabil"]);
    add(fields, profile, true);
    let image = combo(&["Google Play · dengan GApps", "AOSP · tanpa layanan Google"]);
    add(fields, image, true);
    let name = gtk_entry_new();
    gtk_entry_set_placeholder_text(name, c("Nama AVD akan diisi setelah ditinjau").as_ptr());
    gtk_entry_set_max_length(name, 64);
    add(setup, name, false);
    let plan_note = label(
        "Belum ada unduhan. Tinjau versi Android dan paket sebelum membuat AVD.",
        "small",
    );
    add(setup, plan_note, false);
    let choices = row(setup);
    let review_btn = button("Tinjau versi & paket");
    add(choices, review_btn, false);
    let create_btn = button("Buat perangkat");
    style(create_btn, "primary");
    add(choices, create_btn, false);

    let footer = box_card(app);
    let sdk_note = label("Memeriksa Android SDK …", "small");
    add(footer, sdk_note, false);
    let status_row = row(footer);
    let spinner = gtk_spinner_new();
    gtk_widget_set_size_request(spinner, 18, 18);
    add(status_row, spinner, false);
    let status = label("Siap.", "logline");
    gtk_label_set_selectable(status, 1);
    add(status_row, status, true);
    let lk = row(footer);
    for (url, title) in [
        (SDK_GUIDE, "Pasang SDK"),
        (CLI_GUIDE, "Lisensi SDK"),
        (ACCEL_GUIDE, "Akselerasi KVM"),
    ] {
        let link = gtk_link_button_new_with_label(c(url).as_ptr(), c(title).as_ptr());
        add(lk, link, false);
    }

    let state = Box::new(Ui {
        dev,
        dev_note,
        refresh: refresh_btn,
        start: start_btn,
        stop: stop_btn,
        lite,
        profile,
        image,
        name,
        review: review_btn,
        create: create_btn,
        plan_note,
        sdk_note,
        status,
        spinner,
        channels: mpsc::channel(),
        paths: Paths::resolve(),
        overview: RefCell::new(None),
        mode: Cell::new(Work::Idle),
        plan: RefCell::new(None),
        last_created: RefCell::new(None),
        emulator: RefCell::new(None),
        closing: Cell::new(false),
    });
    let data = (&*state as *const Ui).cast_mut().cast();
    connect(w, "destroy", close, data);
    connect_delete(w, delete_event, data);
    for (widget, handler) in [
        (refresh_btn, refresh as unsafe extern "C" fn(Widget, Widget)),
        (review_btn, review),
        (create_btn, create),
        (start_btn, start),
        (stop_btn, stop),
    ] {
        connect(widget, "clicked", handler, data);
    }
    connect(dev, "changed", selected_device, data);
    connect(profile, "changed", changed, data);
    connect(image, "changed", changed, data);
    let ticker = g_timeout_add(100, tick, data);
    state.enabled();
    gtk_widget_show_all(w);
    state.inspect();
    gtk_main();
    g_source_remove(ticker);
}
fn main() {
    unsafe {
        if gtk_init_check(null_mut(), null_mut()) == 0 {
            eprintln!("Android Agent memerlukan sesi desktop Linux (X11 atau Wayland).");
            std::process::exit(1);
        }
        run_ui();
    }
}
