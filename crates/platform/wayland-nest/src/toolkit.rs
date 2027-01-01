use std::convert::Infallible;
use std::ffi::{CString, c_char, c_int};
use std::sync::OnceLock;

use gtk::glib::ffi::{
    GPollFD, g_main_context_check, g_main_context_default, g_main_context_dispatch,
    g_main_context_prepare, g_main_context_query,
};
use gtk::glib::gobject_ffi::{GObject, GObjectClass, g_type_class_ref};
use gtk::glib::translate::IntoGlib as _;
use gtk::prelude::*;

use crate::Nest;

impl Nest {
    pub fn start_gtk(&self) -> Result<(), String> {
        if gtk::is_initialized() {
            return Err("GTK is already running on another display".into());
        }
        let socket = self.socket_name();
        gtk::gdk::set_allowed_backends("wayland");
        let args = ["tcode", "--display", socket]
            .map(|arg| CString::new(arg).map_err(|error| error.to_string()));
        let args = args.into_iter().collect::<Result<Vec<_>, _>>()?;
        let mut pointers: Vec<*mut c_char> =
            args.iter().map(|arg| arg.as_ptr().cast_mut()).collect();
        let mut argc = pointers.len() as c_int;
        let mut argv = pointers.as_mut_ptr();
        // SAFETY: argv points at `argc` NUL-terminated strings that outlive
        // the call; GTK only reorders the pointer array.
        let started = unsafe { gtk::ffi::gtk_init_check(&mut argc, &mut argv) } != 0;
        if !started {
            return Err(format!(
                "GTK could not connect to the nested compositor ({socket})"
            ));
        }
        gtk::init().map_err(|error| error.to_string())?;
        let display = gtk::gdk::Display::default().ok_or("GTK has no display")?;
        if display.type_().name() != "GdkWaylandDisplay" {
            return Err(format!(
                "GTK chose {} instead of the nested compositor",
                display.type_().name()
            ));
        }
        use_text_input_v3();
        Ok(())
    }
}

// upstream: #1430
pub fn redraw_webkit_on_scale_change(webview: &webkit2gtk::WebView) {
    use webkit2gtk::WebViewExt as _;

    // SAFETY: The GTK thread has initialized WebKit and the query takes no arguments.
    if unsafe { webkit2gtk::ffi::webkit_get_minor_version() } >= 54 {
        return;
    }
    webview.connect_scale_factor_notify(|view| {
        let background = view.background_color();
        let mut adjacent = background;
        let step = 1. / 255.;
        adjacent.set_red(if background.red() < 0.5 {
            background.red() + step
        } else {
            background.red() - step
        });
        view.set_background_color(&adjacent);
        view.set_background_color(&background);
    });
}

pub async fn run_gtk() -> Infallible {
    let (requests, waits) = std::sync::mpsc::channel::<(Vec<libc::pollfd>, c_int)>();
    let (answers, woken) = async_channel::bounded::<Vec<libc::pollfd>>(1);
    std::thread::Builder::new()
        .name("gtk-wait".into())
        .spawn(move || {
            for (mut descriptors, timeout) in waits {
                // SAFETY: `descriptors` is a valid array of its own length.
                // A failed poll (EINTR) reports nothing ready, and the next
                // turn asks again.
                unsafe {
                    libc::poll(
                        descriptors.as_mut_ptr(),
                        descriptors.len() as libc::nfds_t,
                        timeout,
                    )
                };
                if answers.send_blocking(descriptors).is_err() {
                    return;
                }
            }
        })
        .expect("spawn the thread that waits for GTK");

    let main = gtk::glib::MainContext::default();
    let _owner = main
        .acquire()
        .expect("GTK's main context is owned by the window thread");
    // SAFETY: the default context is GTK's, and this is GTK's thread.
    let context = unsafe { g_main_context_default() };
    let mut wait: Vec<libc::pollfd> = Vec::new();
    let mut descriptors: Vec<GPollFD> = Vec::new();
    loop {
        let mut priority = 0;
        let mut timeout = 0;
        // SAFETY: the context is acquired by this thread, and `descriptors`
        // is valid for the length passed.
        let count = unsafe {
            g_main_context_prepare(context, &mut priority);
            loop {
                let count = g_main_context_query(
                    context,
                    priority,
                    &mut timeout,
                    descriptors.as_mut_ptr(),
                    descriptors.len() as c_int,
                ) as usize;
                if count <= descriptors.len() {
                    break count;
                }
                descriptors.resize(
                    count,
                    GPollFD {
                        fd: -1,
                        events: 0,
                        revents: 0,
                    },
                );
            }
        };
        wait.clear();
        wait.extend(descriptors[..count].iter().map(|descriptor| libc::pollfd {
            fd: descriptor.fd,
            events: descriptor.events as libc::c_short,
            revents: 0,
        }));
        // SAFETY: Both arrays cover count entries. Pair GLib's prepare and check
        // before yielding so no Wayland read reservation spans a WebKit call.
        unsafe {
            libc::poll(wait.as_mut_ptr(), wait.len() as libc::nfds_t, 0);
            for (descriptor, ready) in descriptors.iter_mut().zip(&wait) {
                descriptor.revents = ready.revents as u16;
            }
            if g_main_context_check(context, priority, descriptors.as_mut_ptr(), count as c_int)
                != 0
            {
                g_main_context_dispatch(context);
                timeout = 0;
            }
        }
        requests
            .send((wait, timeout))
            .expect("the thread that waits for GTK is running");
        wait = woken
            .recv()
            .await
            .expect("the thread that waits for GTK is running");
    }
}

static CONSTRUCTED: OnceLock<Option<unsafe extern "C" fn(*mut GObject)>> = OnceLock::new();

fn use_text_input_v3() {
    if let Some(settings) = gtk::Settings::default() {
        settings.set_gtk_im_module(Some("wayland"));
    }
    if std::env::var_os("GTK_IM_MODULE").is_none_or(|module| module == "wayland") {
        return;
    }
    // SAFETY: the class is referenced for the life of the process, so the
    // pointer stays valid; GTK runs on this thread only, and its class
    // structure is writable by design (subclasses fill it in the same way).
    unsafe {
        let class =
            g_type_class_ref(gtk::IMMulticontext::static_type().into_glib()).cast::<GObjectClass>();
        if CONSTRUCTED.set((*class).constructed).is_ok() {
            (*class).constructed = Some(constructed);
        }
    }
}

unsafe extern "C" fn constructed(object: *mut GObject) {
    if let Some(Some(parent)) = CONSTRUCTED.get() {
        // SAFETY: GObject calls this with the object being constructed.
        unsafe { parent(object) };
    }
    // SAFETY: only `GtkIMMulticontext`'s class has this function.
    unsafe {
        gtk::ffi::gtk_im_multicontext_set_context_id(object.cast(), c"wayland".as_ptr());
    }
}
