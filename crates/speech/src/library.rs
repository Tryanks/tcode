use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::mem::MaybeUninit;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::Once;

#[cfg(linked_engine)]
use transcribe_cpp_sys as _;

pub(crate) const VERSION: &str = "0.6.0";
const OK: c_uint = 0;
const ITN_ON: c_uint = 2;
const ALL_BACKENDS: u32 = u32::MAX;
const CPU_BACKEND: u32 = 1;

macro_rules! api {
    ($($name:ident: fn($($argument:ty),*) $(-> $output:ty)?;)*) => {
        struct Api {
            $($name: unsafe extern "C" fn($($argument),*) $(-> $output)?,)*
        }

        impl Api {
            #[cfg(linked_engine)]
            fn linked() -> Self {
                unsafe extern "C" {
                    $(fn $name($(_: $argument),*) $(-> $output)?;)*
                }
                Self { $($name,)* }
            }

            /// # Safety
            ///
            /// `library` must be transcribe.cpp's, from a release whose functions have these
            /// signatures.
            #[cfg(not(linked_engine))]
            unsafe fn load(library: &libloading::Library) -> Result<Self, libloading::Error> {
                // SAFETY: the caller promises each function has the signature it is read as.
                unsafe {
                    Ok(Self {
                        $($name: *library.get(concat!(stringify!($name), "\0").as_bytes())?,)*
                    })
                }
            }
        }
    };
}

api! {
    transcribe_version: fn() -> *const c_char;
    transcribe_abi_struct_size: fn(c_uint) -> usize;
    transcribe_abi_struct_align: fn(c_uint) -> usize;
    transcribe_status_string: fn(c_int) -> *const c_char;
    transcribe_log_set: fn(Option<LogCallback>, *mut c_void);
    transcribe_backend_init_params_init: fn(*mut BackendInitParams);
    transcribe_init_backends_ex: fn(*const BackendInitParams) -> c_uint;
    transcribe_model_load_file: fn(*const c_char, *const c_void, *mut *mut c_void) -> c_uint;
    transcribe_model_free: fn(*mut c_void);
    transcribe_session_params_init: fn(*mut SessionParams);
    transcribe_session_init: fn(*mut c_void, *const SessionParams, *mut *mut c_void) -> c_uint;
    transcribe_session_free: fn(*mut c_void);
    transcribe_run_params_init: fn(*mut RunParams);
    transcribe_run: fn(*mut c_void, *const f32, c_int, *const RunParams) -> c_uint;
    transcribe_full_text: fn(*const c_void) -> *const c_char;
    transcribe_vad_session_params_init: fn(*mut VadSessionParams);
    transcribe_vad_session_init: fn(*mut c_void, *const VadSessionParams, *mut *mut c_void) -> c_uint;
    transcribe_vad_session_free: fn(*mut c_void);
    transcribe_vad_stream_feed: fn(*mut c_void, *const f32, c_int) -> c_uint;
    transcribe_vad_result_init: fn(*mut VadResult);
    transcribe_vad_get_result: fn(*const c_void, *mut VadResult) -> c_uint;
    transcribe_vad_probs: fn(*const c_void) -> *const f32;
}

type LogCallback = unsafe extern "C" fn(c_uint, *const c_char, *mut c_void);

#[repr(C)]
struct BackendInitParams {
    struct_size: u64,
    artifact_dir: *const c_char,
    allowed_backends: u32,
}

#[repr(C)]
struct SessionParams {
    struct_size: u64,
    n_threads: c_int,
    kv_type: c_uint,
    n_ctx: i32,
}

#[repr(C)]
struct RunParams {
    struct_size: u64,
    task: c_uint,
    timestamps: c_uint,
    pnc: c_uint,
    itn: c_uint,
    diarize: c_uint,
    language: *const c_char,
    target_language: *const c_char,
    keep_special_tags: bool,
    family: *const c_void,
    spec_k_drafts: i32,
    vocabulary: *const *const c_char,
    n_vocabulary: i32,
    prompt: *const c_char,
    prefix: *const c_char,
    transcript_style: c_uint,
}

#[repr(C)]
struct VadSessionParams {
    struct_size: u64,
    n_threads: i32,
}

#[repr(C)]
struct VadResult {
    struct_size: u64,
    n_probs: i32,
    first_frame: i64,
    n_segments: i32,
}

const LAYOUTS: [(c_uint, usize, usize); 5] = [
    layout::<SessionParams>(1),
    layout::<RunParams>(2),
    layout::<BackendInitParams>(15),
    layout::<VadSessionParams>(25),
    layout::<VadResult>(27),
];

const fn layout<T>(id: c_uint) -> (c_uint, usize, usize) {
    (id, size_of::<T>(), align_of::<T>())
}

pub(crate) struct Library {
    api: Api,
}

impl Library {
    #[cfg(linked_engine)]
    pub(crate) fn linked(gpu: bool) -> Result<Self, String> {
        Self::start(Api::linked(), None, gpu)
    }

    #[cfg(not(linked_engine))]
    pub(crate) fn open(dir: &Path, gpu: bool) -> Result<Self, String> {
        let library = load(&dir.join(libloading::library_filename("transcribe")))?;
        // SAFETY: the library was unpacked from an archive whose sha256 Tcode pins, a build of
        // the release VERSION names; `start` checks that version before calling anything else.
        let api = unsafe { Api::load(&library) }.map_err(|error| {
            format!(
                "the speech engine lacks a function Tcode calls: {}",
                reason(&error)
            )
        })?;
        std::mem::forget(library);
        Self::start(api, Some(&c_path(dir)?), gpu)
    }

    fn start(api: Api, dir: Option<&CStr>, gpu: bool) -> Result<Self, String> {
        // SAFETY: transcribe_version returns a static string.
        let version = unsafe { text((api.transcribe_version)()) };
        if version != VERSION {
            return Err(format!(
                "the speech engine is transcribe.cpp {version}, but Tcode was built for {VERSION}"
            ));
        }
        for (id, size, align) in LAYOUTS {
            // SAFETY: both take any struct id and answer 0 for one they do not know.
            let laid_out = unsafe {
                (
                    (api.transcribe_abi_struct_size)(id),
                    (api.transcribe_abi_struct_align)(id),
                )
            };
            if laid_out != (size, align) {
                return Err(format!(
                    "the speech engine lays out its struct {id} as {laid_out:?}, not as the {:?} Tcode was built for",
                    (size, align)
                ));
            }
        }
        static LOGGING: Once = Once::new();
        // SAFETY: forward is a log callback that lives as long as the process.
        LOGGING.call_once(|| unsafe { (api.transcribe_log_set)(Some(forward), null_mut()) });
        let library = Self { api };
        // SAFETY: BackendInitParams holds only integers and a pointer, and this is its initializer.
        let mut params = unsafe { initialized(library.api.transcribe_backend_init_params_init) };
        params.artifact_dir = dir.map_or(null(), CStr::as_ptr);
        params.allowed_backends = if gpu { ALL_BACKENDS } else { CPU_BACKEND };
        // SAFETY: params is initialized, and its directory outlives the call.
        let status = unsafe { (library.api.transcribe_init_backends_ex)(&params) };
        library.check(status, "start the speech engine")?;
        Ok(library)
    }

    pub(crate) fn model(&self, path: &Path) -> Result<Model<'_>, String> {
        let file = c_path(path)?;
        let mut raw = null_mut();
        // SAFETY: the path is NUL-terminated, null params asks for the defaults, and raw
        // receives the model.
        let status =
            unsafe { (self.api.transcribe_model_load_file)(file.as_ptr(), null(), &mut raw) };
        self.check(status, &format!("load {}", path.display()))?;
        Ok(Model { library: self, raw })
    }

    fn check(&self, status: c_uint, doing: &str) -> Result<(), String> {
        if status == OK {
            return Ok(());
        }
        // SAFETY: transcribe_status_string takes any int and returns a static string.
        let described = unsafe { text((self.api.transcribe_status_string)(status as c_int)) };
        Err(format!("could not {doing}: {described}"))
    }
}

pub(crate) struct Model<'l> {
    library: &'l Library,
    raw: *mut c_void,
}

impl Model<'_> {
    pub(crate) fn session(&self, threads: usize) -> Result<Session<'_>, String> {
        let api = &self.library.api;
        // SAFETY: SessionParams holds only integers, and this is its initializer.
        let mut params = unsafe { initialized(api.transcribe_session_params_init) };
        params.n_threads = threads as c_int;
        let mut raw = null_mut();
        // SAFETY: the model is loaded, params is initialized, and raw receives the session.
        let status = unsafe { (api.transcribe_session_init)(self.raw, &params, &mut raw) };
        self.library.check(status, "start recognizing speech")?;
        // SAFETY: RunParams holds only integers, a bool and pointers, and this is its initializer.
        let mut run = unsafe { initialized(api.transcribe_run_params_init) };
        run.itn = ITN_ON;
        Ok(Session {
            model: self,
            raw,
            run,
        })
    }

    pub(crate) fn speech_detector(&self) -> Result<SpeechDetector<'_>, String> {
        let api = &self.library.api;
        // SAFETY: VadSessionParams holds only integers, and this is its initializer.
        let mut params = unsafe { initialized(api.transcribe_vad_session_params_init) };
        params.n_threads = 1;
        let mut raw = null_mut();
        // SAFETY: the model is loaded, params is initialized, and raw receives the session.
        let status = unsafe { (api.transcribe_vad_session_init)(self.raw, &params, &mut raw) };
        self.library.check(status, "start detecting speech")?;
        Ok(SpeechDetector { model: self, raw })
    }
}

impl Drop for Model<'_> {
    fn drop(&mut self) {
        // SAFETY: every session borrowed this model and has been freed before it.
        unsafe { (self.library.api.transcribe_model_free)(self.raw) }
    }
}

pub(crate) struct Session<'m> {
    model: &'m Model<'m>,
    raw: *mut c_void,
    run: RunParams,
}

impl Session<'_> {
    pub(crate) fn run(&mut self, audio: &[f32]) -> Result<String, String> {
        let library = self.model.library;
        // SAFETY: audio holds the samples it says, and the run params are initialized.
        let status = unsafe {
            (library.api.transcribe_run)(self.raw, audio.as_ptr(), audio.len() as c_int, &self.run)
        };
        library.check(status, "recognize speech")?;
        // SAFETY: the transcript stays valid until the next run, which takes &mut self.
        Ok(unsafe { text((library.api.transcribe_full_text)(self.raw)) })
    }
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        // SAFETY: the session is freed once, before its model.
        unsafe { (self.model.library.api.transcribe_session_free)(self.raw) }
    }
}

pub(crate) struct SpeechDetector<'m> {
    model: &'m Model<'m>,
    raw: *mut c_void,
}

impl SpeechDetector<'_> {
    pub(crate) fn feed(&mut self, audio: &[f32]) -> Result<&[f32], String> {
        let library = self.model.library;
        let api = &library.api;
        // SAFETY: audio holds the samples it says.
        let status = unsafe {
            (api.transcribe_vad_stream_feed)(self.raw, audio.as_ptr(), audio.len() as c_int)
        };
        library.check(status, "detect speech")?;
        // SAFETY: VadResult holds only integers, and this is its initializer.
        let mut result = unsafe { initialized(api.transcribe_vad_result_init) };
        // SAFETY: result is initialized for the library to fill.
        let status = unsafe { (api.transcribe_vad_get_result)(self.raw, &mut result) };
        library.check(status, "detect speech")?;
        // SAFETY: the probabilities stay valid until the next feed, which takes &mut self.
        let probabilities = unsafe { (api.transcribe_vad_probs)(self.raw) };
        if probabilities.is_null() {
            return Ok(&[]);
        }
        // SAFETY: the library holds n_probs probabilities there.
        Ok(unsafe {
            std::slice::from_raw_parts(probabilities, usize::try_from(result.n_probs).unwrap_or(0))
        })
    }
}

impl Drop for SpeechDetector<'_> {
    fn drop(&mut self) {
        // SAFETY: the session is freed once, before its model.
        unsafe { (self.model.library.api.transcribe_vad_session_free)(self.raw) }
    }
}

/// # Safety
///
/// All-zero bytes must be a valid `T`, and `init` must be the library's initializer for `T`.
unsafe fn initialized<T>(init: unsafe extern "C" fn(*mut T)) -> T {
    let mut value = MaybeUninit::zeroed();
    // SAFETY: the caller promises zeroes are a valid T and that init writes one.
    unsafe {
        init(value.as_mut_ptr());
        value.assume_init()
    }
}

/// # Safety
///
/// `text` must be null or a NUL-terminated string that stays valid during the call.
unsafe fn text(text: *const c_char) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: the caller promises a NUL-terminated string.
    unsafe { CStr::from_ptr(text) }
        .to_string_lossy()
        .into_owned()
}

fn c_path(path: &Path) -> Result<CString, String> {
    path.to_str()
        .and_then(|path| CString::new(path).ok())
        .ok_or_else(|| format!("the speech engine cannot open {}", path.display()))
}

extern "C" fn forward(level: c_uint, message: *const c_char, _: *mut c_void) {
    let level = match level {
        1 | 5 => log::Level::Info,
        2 => log::Level::Warn,
        3 => log::Level::Error,
        4 => log::Level::Debug,
        _ => return,
    };
    // SAFETY: the library passes a NUL-terminated message that lives through the call.
    let message = unsafe { text(message) };
    log::log!(target: "transcribe", level, "{}", message.trim_end());
}

#[cfg(all(not(linked_engine), windows))]
fn load(path: &Path) -> Result<libloading::Library, String> {
    use libloading::os::windows::{
        LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, Library,
    };
    const RUNTIME: [&str; 3] = ["msvcp140.dll", "vcruntime140.dll", "vcruntime140_1.dll"];
    // SAFETY: loading the engine runs its initializers, which is what it was downloaded for.
    unsafe {
        Library::load_with_flags(
            path,
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
        )
    }
    .map(Into::into)
    .map_err(|error| {
        let missing = RUNTIME.into_iter().find(|&runtime| {
            // SAFETY: loading a Visual C++ runtime library runs only its own initializers.
            unsafe { Library::load_with_flags(runtime, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS) }.is_err()
        });
        match missing {
            Some(runtime) => format!(
                "the speech engine needs the Microsoft Visual C++ Redistributable, and {runtime} is missing: install it from https://aka.ms/vc14/vc_redist.x64.exe and dictate again"
            ),
            None => format!(
                "could not load the speech engine {}: {}",
                path.display(),
                reason(&error)
            ),
        }
    })
}

#[cfg(all(not(linked_engine), not(windows)))]
fn load(path: &Path) -> Result<libloading::Library, String> {
    // SAFETY: loading the engine runs its initializers, which is what it was downloaded for.
    unsafe { libloading::Library::new(path) }.map_err(|error| {
        format!(
            "could not load the speech engine {}: {}",
            path.display(),
            reason(&error)
        )
    })
}

#[cfg(not(linked_engine))]
fn reason(error: &libloading::Error) -> String {
    match std::error::Error::source(error) {
        Some(system) => format!("{error}: {system}"),
        None => error.to_string(),
    }
}
