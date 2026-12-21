//! Native device manager. No web view, no Android guest embedded in the manager.
mod backend;
mod gtk;

use backend::{Overview, Paths, Plan, Update, ACCEL_GUIDE, CLI_GUIDE, SDK_GUIDE};
use gtk::*;
use std::{
    cell::{Cell, RefCell},
    ffi::{CStr, OsStr},
    os::unix::ffi::OsStrExt,
    path::PathBuf,
    ptr::null_mut,
    sync::mpsc::{self, Receiver, Sender},
};

const CSS: &str = r#"
window, scrolledwindow, viewport { background:#0d1620; color:#e8f0f4; }
.AppShell { background:#0d1620; color:#e8f0f4; }
.BrandMark {
    background:#8de7c0; color:#102b25; border-radius:10px; min-width:37px; min-height:37px;
    font-size:12px; font-weight:800; letter-spacing:1px;
}
.BrandName { color:#eff9f6; font-size:14px; font-weight:700; }
.BrandSub { color:#92a7b1; font-size:11px; }
.HeaderPill {
    background:#13242d; color:#acd9c8; border:1px solid #253e44;
    border-radius:14px; padding:4px 10px; font-size:10px; font-weight:700; letter-spacing:1px;
}
.HeroKicker { color:#8de7c0; font-size:10px; font-weight:800; letter-spacing:2px; }
.HeroTitle { color:#f0f8f6; font-size:32px; font-weight:800; }
.HeroSub { color:#9bb0ba; font-size:13px; }
.Card {
    background:#15222c; border:1px solid #263744; border-radius:15px; padding:17px;
}
.CardPrimary { background:#15262e; border-color:#2b4248; }
.CardIndex { color:#8de7c0; font-size:10px; font-weight:800; letter-spacing:1.5px; }
.CardTitle { color:#eff9f6; font-size:19px; font-weight:800; }
.CardHint { color:#9bb0ba; font-size:12px; }
.FieldLabel { color:#bacbd3; font-size:10px; font-weight:700; letter-spacing:1px; }
.DevicePane { background:#101c26; border:1px solid #29404a; border-radius:10px; padding:13px; }
.NoteBox { background:#101c26; border:1px solid #2a3d47; border-radius:8px; padding:9px 10px; }
.Status { color:#cbddd9; font-size:12px; }
.StatusBox { background:#13212b; border:1px solid #263744; border-radius:10px; padding:10px 12px; }
.DetailExpander { color:#a1b4bf; font-size:12px; }
button, combobox button {
    background-image:none; background-color:#20323e; color:#eaf5f2; border:1px solid #35505a;
    text-shadow:none; box-shadow:none; border-radius:8px; padding:6px 11px; font-weight:700; min-height:24px;
}
button:hover, combobox button:hover { background-color:#29434e; border-color:#456772; }
button:disabled, combobox button:disabled { background-color:#182932; color:#899fa9; border-color:#283b45; }
button.Primary { background-color:#8be4bf; color:#122a25; border-color:#8be4bf; }
button.Primary:hover { background-color:#a4efd0; border-color:#a4efd0; }
button.Primary:disabled { background-color:#243e43; color:#94aeb0; border-color:#34545a; }
button.Ghost { background-color:transparent; }
button.Ghost:hover { background-color:#253b46; }
combobox arrow { color:#b8d0d2; }
entry {
    background:#101c26; color:#eaf5f2; border:1px solid #36505a; border-radius:8px;
    box-shadow:none; padding:6px 9px; min-height:22px;
}
entry:focus { border-color:#8de7c0; }
checkbutton { color:#d6e5e8; }
check { background:#14242e; border-radius:4px; color:#112821; border:1px solid #53707a; box-shadow:none; }
check:checked { background:#8de7c0; }
button.link, button:link, button:visited { background:transparent; color:#95d9c0; border-color:transparent; }
button.link label, button:link label, button:visited label { color:#95d9c0;  }
"#;

struct Ui {
    window: Widget,
    home: Widget,
    active_avd: RefCell<Option<String>>,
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
    InstallingHome,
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
        gtk_widget_set_sensitive(
            self.home, (idle && self.active_avd.borrow().is_some()
                && self.paths.as_ref().is_ok_and(Paths::has_home)) as i32,
        );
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
                let blocked = matches!(info.kvm.as_str(), "missing" | "denied");
                let sdk_missing = !info.can_create;
                self.overview.replace(Some(info));
                if let Some(name) = created {
                    self.status(&format!(
                        "AVD {name} siap. Klik Mulai Android untuk membuka emulator."
                    ));
                } else if sdk_missing {
                    self.status("Android SDK belum siap. Lihat bantuan pemasangan di bawah.");
                } else if blocked {
                    self.status("KVM belum tersedia. Perangkat boleh dibuat, tetapi emulator belum bisa boot.");
                } else {
                    self.status("Siap. Pilih perangkat atau tinjau paket untuk membuat AVD baru.");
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
            Update::HomeInstalled(message) => {
                self.set_mode(Work::Idle);
                self.status(&message);
            }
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
                self.active_avd.replace(None);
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
        u.active_avd.replace(Some(name.clone()));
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
unsafe extern "C" fn install_home(_: Widget, data: Widget) {
    let u = ui(data);
    let Some(avd) = u.active_avd.borrow().clone() else { return; };
    let Ok(paths) = &u.paths else { return; };
    let dialog = gtk_file_chooser_native_new(
        c(&format!("Pasang Android Agent Home pada {avd}")).as_ptr(),
        u.window, 0, c("Pasang APK").as_ptr(), c("Batal").as_ptr(),
    );
    let filter = gtk_file_filter_new();
    gtk_file_filter_set_name(filter, c("Paket Android (*.apk)").as_ptr());
    gtk_file_filter_add_pattern(filter, c("*.apk").as_ptr());
    gtk_file_chooser_add_filter(dialog, filter);
    let path = if gtk_native_dialog_run(dialog) == -3 {
        let p = gtk_file_chooser_get_filename(dialog);
        if p.is_null() { None } else {
            let path = PathBuf::from(OsStr::from_bytes(CStr::from_ptr(p).to_bytes()));
            g_free(p.cast());
            Some(path)
        }
    } else { None };
    gtk_native_dialog_destroy(dialog);
    g_object_unref(dialog);
    let Some(path) = path else { return; };
    if u.mode.get() != Work::Idle || u.active_avd.borrow().as_deref() != Some(avd.as_str()) {
        u.status("Emulator sudah berhenti atau berubah. Jalankan kembali sebelum memasang APK.");
        return;
    }
    u.set_mode(Work::InstallingHome);
    u.status(&format!("Memeriksa dan memasang Android Agent Home pada {avd} …"));
    backend::install_home(paths.clone(), u.channels.0.clone(), avd, path);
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
    if matches!(u.mode.get(), Work::Create | Work::InstallingHome) {
        u.status("Pemasangan sedang berjalan. Tunggu sebelum menutup aplikasi.");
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
unsafe fn group(outer: Widget, eyebrow: &str, title: &str, hint: &str) {
    let p = gtk_box_new(VERTICAL, 3);
    add(outer, p, false);
    add(p, label(eyebrow, "CardIndex"), false);
    add(p, label(title, "CardTitle"), false);
    add(p, label(hint, "CardHint"), false);
}

unsafe extern "C" fn adapt_columns(_: Widget, allocation: *const Allocation, panels: Widget) {
    let wide = (*allocation).width >= 780;
    let direction = if wide { HORIZONTAL } else { VERTICAL };
    if gtk_orientable_get_orientation(panels) != direction {
        gtk_orientable_set_orientation(panels, direction);
        gtk_box_set_homogeneous(panels, wide as Bool);
    }
}

unsafe fn run_ui() {
    let w = gtk_window_new(0);
    gtk_window_set_title(w, c("Android Agent for Linux").as_ptr());
    gtk_window_set_icon_name(w, c("io.github.Maftuuh1922.AndroidAgentLinux").as_ptr());
    gtk_window_set_default_size(w, 960, 680);
    gtk_window_set_position(w, 1);
    css(CSS);

    let scrolled = gtk_scrolled_window_new(null_mut(), null_mut());
    gtk_scrolled_window_set_policy(scrolled, 2, 1);
    gtk_container_add(w, scrolled);
    let app = gtk_box_new(VERTICAL, 15);
    gtk_container_add(scrolled, app);
    style(app, "AppShell");
    margin(app, 24);

    let top = row(app);
    let mark = gtk_label_new(c("AA").as_ptr());
    style(mark, "BrandMark");
    add(top, mark, false);
    let brand = gtk_box_new(VERTICAL, 1);
    add(top, brand, true);
    add(brand, label("Android Agent for Linux", "BrandName"), false);
    add(brand, label("Pengelola Android SDK", "BrandSub"), false);
    let tag = label("AVD LOKAL", "HeaderPill");
    gtk_widget_set_valign(tag, CENTER);
    gtk_label_set_line_wrap(tag, 0);
    add(top, tag, false);

    let header = gtk_box_new(VERTICAL, 3);
    gtk_widget_set_margin_top(header, 7);
    gtk_widget_set_margin_bottom(header, 2);
    add(app, header, false);
    add(header, label("WORKSPACE", "HeroKicker"), false);
    add(header, label("Perangkat virtual", "HeroTitle"), false);
    add(
        header,
        label(
            "Buat perangkat uji dan buka emulator Android, langsung dari desktop.",
            "HeroSub",
        ),
        false,
    );

    let panels = gtk_box_new(HORIZONTAL, 14);
    gtk_box_set_homogeneous(panels, 1);
    connect_responsive(w, adapt_columns, panels);
    add(app, panels, false);

    let device = gtk_box_new(VERTICAL, 12);
    gtk_widget_set_size_request(device, 290, -1);
    style(device, "Card");
    style(device, "CardPrimary");
    add(panels, device, true);
    group(
        device,
        "01  •  EMULATOR",
        "Jalankan Android",
        "Pilih perangkat yang sudah ada di Android SDK.",
    );
    let device_pane = gtk_box_new(VERTICAL, 7);
    style(device_pane, "DevicePane");
    add(device, device_pane, false);
    add(device_pane, label("PILIH PERANGKAT", "FieldLabel"), false);
    let dev = combo(&[]);
    gtk_widget_set_hexpand(dev, 1);
    add(device_pane, dev, false);
    let dev_note = label("Mencari AVD dari Android SDK …", "CardHint");
    add(device, dev_note, false);

    let lite = gtk_check_button_new_with_label(c("Alokasi Lite saat menjalankan").as_ptr());
    add(device, lite, false);
    add(
        device,
        label("Batasi emulator ke 2 CPU virtual dan RAM 2 GB.", "CardHint"),
        false,
    );

    let spacer = gtk_box_new(VERTICAL, 0);
    add(device, spacer, true);
    let actions = row(device);
    let start_btn = button("Mulai Android");
    style(start_btn, "Primary");
    add(actions, start_btn, true);
    let stop_btn = button("Hentikan");
    style(stop_btn, "Ghost");
    add(actions, stop_btn, false);
    let refresh_btn = button("Segarkan");
    style(refresh_btn, "Ghost");
    add(actions, refresh_btn, false);
    let home_group = gtk_expander_new(c("Tampilan Android opsional").as_ptr());
    let home_body = gtk_box_new(VERTICAL, 6);
    gtk_widget_set_margin_top(home_body, 6);
    gtk_container_add(home_group, home_body);
    add(device, home_group, false);
    add(home_body, label("Setelah Android menyala, pilih APK Android Agent Home untuk ikon, dock, dan daftar aplikasi baru.", "CardHint"), false);
    let home_btn = button("Pilih dan pasang APK…");
    add(home_body, home_btn, false);

    let setup = gtk_box_new(VERTICAL, 9);
    gtk_widget_set_size_request(setup, 290, -1);
    style(setup, "Card");
    add(panels, setup, true);
    group(
        setup,
        "02  •  KONFIGURASI",
        "Buat perangkat baru",
        "Tinjau versi Android sebelum mengunduh paket SDK.",
    );
    let fields = gtk_box_new(VERTICAL, 4);
    add(setup, fields, false);
    add(fields, label("PROFIL ANDROID", "FieldLabel"), false);
    let profile = combo(&["Lite · untuk laptop spek rendah", "Terbaru · API stabil"]);
    add(fields, profile, false);
    let services = label("LAYANAN GOOGLE", "FieldLabel");
    gtk_widget_set_margin_top(services, 4);
    add(fields, services, false);
    let image = combo(&["Google Play · dengan GApps", "AOSP · tanpa layanan Google"]);
    add(fields, image, false);
    let nl = label("NAMA PERANGKAT", "FieldLabel");
    gtk_widget_set_margin_top(nl, 4);
    add(fields, nl, false);
    let name = gtk_entry_new();
    gtk_entry_set_placeholder_text(name, c("Otomatis setelah paket ditinjau").as_ptr());
    gtk_entry_set_max_length(name, 64);
    add(fields, name, false);
    let plan_note = label(
        "Belum ada unduhan. Tinjau versi Android dan paket sebelum membuat AVD.",
        "CardHint",
    );
    style(plan_note, "NoteBox");
    add(setup, plan_note, false);
    let choices = row(setup);
    let review_btn = button("Tinjau paket");
    add(choices, review_btn, true);
    let create_btn = button("Buat perangkat");
    style(create_btn, "Primary");
    add(choices, create_btn, false);

    let status_row = row(app);
    style(status_row, "StatusBox");
    let spinner = gtk_spinner_new();
    gtk_widget_set_size_request(spinner, 14, 14);
    add(status_row, spinner, false);
    let status = label("Siap.", "Status");
    gtk_label_set_selectable(status, 1);
    add(status_row, status, true);

    let details = gtk_expander_new(c("SDK, akselerasi & bantuan").as_ptr());
    style(details, "DetailExpander");
    add(app, details, false);
    let footer = gtk_box_new(VERTICAL, 2);
    gtk_widget_set_margin_top(footer, 5);
    gtk_container_add(details, footer);
    let sdk_note = label("Memeriksa Android SDK …", "CardHint");
    add(footer, sdk_note, false);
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
        window: w,
        home: home_btn,
        active_avd: RefCell::new(None),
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
        (home_btn, install_home),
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
