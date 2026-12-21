#![allow(dead_code)]
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::null_mut;

pub type Widget = *mut c_void;
pub type Bool = c_int;
pub const VERTICAL: c_int = 1;
pub const HORIZONTAL: c_int = 0;
pub const START: c_int = 1;
pub const CENTER: c_int = 3;

#[link(name = "libgtk-3.so.0", kind = "dylib", modifiers = "+verbatim")]
extern "C" {
    pub fn gtk_init_check(argc: *mut c_int, argv: *mut *mut *mut c_char) -> Bool;
    pub fn gtk_main();
    pub fn gtk_main_quit();
    pub fn gtk_widget_set_valign(widget: Widget, align: c_int);
    pub fn gtk_expander_new(label: *const c_char) -> Widget;
    pub fn gtk_orientable_get_orientation(widget: Widget) -> c_int;
    pub fn gtk_orientable_set_orientation(widget: Widget, orientation: c_int);
    pub fn gtk_box_set_homogeneous(box_widget: Widget, homogeneous: Bool);
    pub fn gtk_window_new(window_type: c_int) -> Widget;
    pub fn gtk_file_chooser_native_new(title: *const c_char, parent: Widget, action: c_int,
        accept: *const c_char, cancel: *const c_char) -> Widget;
    pub fn gtk_file_chooser_get_filename(chooser: Widget) -> *mut c_char;
    pub fn gtk_native_dialog_run(dialog: Widget) -> c_int;
    pub fn gtk_native_dialog_destroy(dialog: Widget);
    pub fn gtk_file_filter_new() -> Widget;
    pub fn gtk_file_filter_set_name(filter: Widget, name: *const c_char);
    pub fn gtk_file_filter_add_pattern(filter: Widget, pattern: *const c_char);
    pub fn gtk_file_chooser_add_filter(chooser: Widget, filter: Widget);
    pub fn gtk_window_set_default_size(window: Widget, width: c_int, height: c_int);
    pub fn gtk_window_set_title(window: Widget, title: *const c_char);
    pub fn gtk_window_set_icon_name(window: Widget, name: *const c_char);
    pub fn gtk_window_set_position(window: Widget, pos: c_int);
    pub fn gtk_container_add(container: Widget, widget: Widget);
    pub fn gtk_box_new(orientation: c_int, spacing: c_int) -> Widget;
    pub fn gtk_box_pack_start(
        container: Widget,
        widget: Widget,
        expand: Bool,
        fill: Bool,
        padding: c_uint,
    );
    pub fn gtk_label_new(text: *const c_char) -> Widget;
    pub fn gtk_label_set_text(label: Widget, text: *const c_char);
    pub fn gtk_label_set_xalign(label: Widget, xalign: f32);
    pub fn gtk_label_set_line_wrap(label: Widget, wrap: Bool);
    pub fn gtk_label_set_selectable(label: Widget, selectable: Bool);
    pub fn gtk_button_new_with_label(text: *const c_char) -> Widget;
    pub fn gtk_check_button_new_with_label(text: *const c_char) -> Widget;
    pub fn gtk_toggle_button_get_active(btn: Widget) -> Bool;
    pub fn gtk_toggle_button_set_active(btn: Widget, active: Bool);
    pub fn gtk_combo_box_text_new() -> Widget;
    pub fn gtk_combo_box_text_append_text(combo: Widget, text: *const c_char);
    pub fn gtk_combo_box_text_remove_all(combo: Widget);
    pub fn gtk_combo_box_text_get_active_text(combo: Widget) -> *mut c_char;
    pub fn gtk_combo_box_get_active(combo: Widget) -> c_int;
    pub fn gtk_combo_box_set_active(combo: Widget, index: c_int);
    pub fn gtk_entry_new() -> Widget;
    pub fn gtk_entry_set_placeholder_text(entry: Widget, text: *const c_char);
    pub fn gtk_entry_set_text(entry: Widget, text: *const c_char);
    pub fn gtk_entry_get_text(entry: Widget) -> *const c_char;
    pub fn gtk_entry_set_max_length(entry: Widget, len: c_int);
    pub fn gtk_spinner_new() -> Widget;
    pub fn gtk_spinner_start(spinner: Widget);
    pub fn gtk_spinner_stop(spinner: Widget);
    pub fn gtk_link_button_new_with_label(uri: *const c_char, text: *const c_char) -> Widget;
    pub fn gtk_widget_show_all(widget: Widget);
    pub fn gtk_widget_set_sensitive(widget: Widget, enabled: Bool);
    pub fn gtk_widget_set_margin_start(widget: Widget, margin: c_int);
    pub fn gtk_widget_set_margin_end(widget: Widget, margin: c_int);
    pub fn gtk_widget_set_margin_top(widget: Widget, margin: c_int);
    pub fn gtk_widget_set_margin_bottom(widget: Widget, margin: c_int);
    pub fn gtk_widget_set_halign(widget: Widget, align: c_int);
    pub fn gtk_widget_set_hexpand(widget: Widget, expand: Bool);
    pub fn gtk_widget_set_size_request(widget: Widget, width: c_int, height: c_int);
    pub fn gtk_widget_get_style_context(widget: Widget) -> Widget;
    pub fn gtk_style_context_add_class(ctx: Widget, class_name: *const c_char);
    pub fn gtk_style_context_add_provider_for_screen(
        screen: Widget,
        provider: Widget,
        priority: c_uint,
    );
    pub fn gtk_css_provider_new() -> Widget;
    pub fn gtk_css_provider_load_from_data(
        provider: Widget,
        data: *const c_char,
        len: isize,
        error: *mut Widget,
    ) -> Bool;
    pub fn gtk_scrolled_window_new(hadj: Widget, vadj: Widget) -> Widget;
    pub fn gtk_scrolled_window_set_policy(scrolled: Widget, h: c_int, v: c_int);
}
#[link(name = "libgdk-3.so.0", kind = "dylib", modifiers = "+verbatim")]
extern "C" {
    pub fn gdk_screen_get_default() -> Widget;
}
#[link(name = "libgobject-2.0.so.0", kind = "dylib", modifiers = "+verbatim")]
extern "C" {
    pub fn g_signal_connect_data(
        instance: Widget,
        signal: *const c_char,
        cb: Option<unsafe extern "C" fn()>,
        data: Widget,
        drop: Widget,
        flags: c_uint,
    ) -> usize;
    pub fn g_object_unref(object: Widget);
}
#[link(name = "libglib-2.0.so.0", kind = "dylib", modifiers = "+verbatim")]
extern "C" {
    pub fn g_timeout_add(
        ms: c_uint,
        callback: unsafe extern "C" fn(Widget) -> Bool,
        data: Widget,
    ) -> c_uint;
    pub fn g_source_remove(id: c_uint) -> Bool;
    pub fn g_free(data: Widget);
}
pub fn c(text: &str) -> CString {
    CString::new(text.replace('\0', "�")).expect("NULs removed")
}
pub unsafe fn label(text: &str, class: &str) -> Widget {
    let w = gtk_label_new(c(text).as_ptr());
    gtk_label_set_xalign(w, 0.0);
    gtk_label_set_line_wrap(w, 1);
    if !class.is_empty() {
        style(w, class);
    }
    w
}
pub unsafe fn style(widget: Widget, class: &str) {
    gtk_style_context_add_class(gtk_widget_get_style_context(widget), c(class).as_ptr());
}
pub unsafe fn button(text: &str) -> Widget {
    gtk_button_new_with_label(c(text).as_ptr())
}
pub unsafe fn combo(options: &[&str]) -> Widget {
    let w = gtk_combo_box_text_new();
    for value in options {
        gtk_combo_box_text_append_text(w, c(value).as_ptr());
    }
    gtk_combo_box_set_active(w, 0);
    w
}
pub unsafe fn text(w: Widget, value: &str) {
    gtk_label_set_text(w, c(value).as_ptr());
}
pub unsafe fn entry_text(w: Widget) -> String {
    CStr::from_ptr(gtk_entry_get_text(w))
        .to_string_lossy()
        .into_owned()
}
pub unsafe fn selected(w: Widget) -> Option<String> {
    let p = gtk_combo_box_text_get_active_text(w);
    if p.is_null() {
        return None;
    }
    let value = CStr::from_ptr(p).to_string_lossy().into_owned();
    g_free(p.cast());
    Some(value)
}
pub unsafe fn add(box_widget: Widget, child: Widget, expand: bool) {
    gtk_box_pack_start(box_widget, child, expand as Bool, 1, 0);
}
pub unsafe fn margin(w: Widget, n: c_int) {
    gtk_widget_set_margin_start(w, n);
    gtk_widget_set_margin_end(w, n);
    gtk_widget_set_margin_top(w, n);
    gtk_widget_set_margin_bottom(w, n);
}
pub unsafe fn connect(
    w: Widget,
    event: &str,
    handler: unsafe extern "C" fn(Widget, Widget),
    data: Widget,
) {
    g_signal_connect_data(
        w,
        c(event).as_ptr(),
        Some(std::mem::transmute::<
            unsafe extern "C" fn(Widget, Widget),
            unsafe extern "C" fn(),
        >(handler)),
        data,
        null_mut(),
        0,
    );
}
pub unsafe fn css(data: &str) {
    let screen = gdk_screen_get_default();
    if screen.is_null() {
        return;
    }
    let p = gtk_css_provider_new();
    gtk_css_provider_load_from_data(p, c(data).as_ptr(), -1, null_mut());
    gtk_style_context_add_provider_for_screen(screen, p, 600);
    g_object_unref(p);
}

pub unsafe fn connect_delete(
    w: Widget,
    handler: unsafe extern "C" fn(Widget, Widget, Widget) -> Bool,
    data: Widget,
) {
    g_signal_connect_data(
        w,
        c("delete-event").as_ptr(),
        Some(std::mem::transmute::<
            unsafe extern "C" fn(Widget, Widget, Widget) -> Bool,
            unsafe extern "C" fn(),
        >(handler)),
        data,
        null_mut(),
        0,
    );
}

#[repr(C)]
pub struct Allocation {
    pub x: c_int,
    pub y: c_int,
    pub width: c_int,
    pub height: c_int,
}

pub unsafe fn connect_responsive(
    w: Widget,
    handler: unsafe extern "C" fn(Widget, *const Allocation, Widget),
    data: Widget,
) {
    g_signal_connect_data(
        w,
        c("size-allocate").as_ptr(),
        Some(std::mem::transmute::<
            unsafe extern "C" fn(Widget, *const Allocation, Widget),
            unsafe extern "C" fn(),
        >(handler)),
        data,
        null_mut(),
        0,
    );
}
