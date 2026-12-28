//! Translates one ShaderToy fragment for the private engine's Metal pipeline.
//!
//! ```ignore-linux
//! # fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
//! let prefix = "layout(location = 0) out vec4 _fragColor;";
//! let metal = xtty_shader::load(prefix, "tests/red.glsl")?;
//! assert!(metal.to_bytes().starts_with(b"#define "));
//! # Ok(())
//! # }
//! ```
#![cfg(target_os = "macos")]
use std::ffi::{CStr, CString, OsStr, c_char};
use std::fs::File;
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use naga::{ResourceBinding, ShaderStage, back::msl, front::glsl, valid};

/// Translate one trusted UTF-8 fragment using the consuming engine's GLSL bindings.
///
/// # Errors
/// Fails on file or encoding errors, inputs over 4 MiB, or translation errors.
pub fn load(prefix: &str, path: impl AsRef<Path>) -> Result<CString, Box<dyn std::error::Error + Send + Sync>> {
    const LIMIT: usize = 4 * 1024 * 1024;
    let mut shader = String::new();
    File::open(path)?.take((LIMIT + 1) as u64).read_to_string(&mut shader)?;
    if shader.len() > LIMIT {
        return Err("shader exceeds 4 MiB".into());
    }
    // Naga needs callees before callers. Keep main after the user's helpers.
    let source = format!(
        "#version 450 core\n#define GHOSTTY_SPLIT_SAMPLER 1\n{prefix}\n{shader}\n\
         void main() {{ mainImage(_fragColor, gl_FragCoord.xy); }}\n"
    );
    let mut module = glsl::Frontend::default()
        .parse(&glsl::Options::from(ShaderStage::Fragment), &source)
        .map_err(|error| error.emit_to_string(&source))?;
    let [entry] = module.entry_points.as_mut_slice() else {
        return Err("expected one fragment entry point".into());
    };
    entry.name = "ghosttyFragment".into();
    let info = valid::Validator::new(valid::ValidationFlags::all(), msl::supported_capabilities())
        .validate(&module)
        .map_err(|error| error.emit_to_string(&source))?;
    let mut resources = msl::EntryPointResources::default();
    for (binding, target) in [
        (0, msl::BindTarget { texture: Some(0), ..Default::default() }),
        (1, msl::BindTarget { buffer: Some(1), ..Default::default() }),
        (2, msl::BindTarget { sampler: Some(msl::BindSamplerTarget::Resource(0)), ..Default::default() }),
    ] {
        resources.resources.insert(ResourceBinding { group: 0, binding }, target);
    }
    let options = msl::Options {
        lang_version: (2, 3),
        fake_missing_bindings: false,
        per_entry_point_map: [("ghosttyFragment".into(), resources)].into(),
        ..Default::default()
    };
    let (text, translation) = msl::write_string(&module, &info, &options, &msl::PipelineOptions::default())?;
    let name = translation.entry_point_names.into_iter().next().ok_or("missing Metal entry point")??;
    // Metal pipeline creation looks up main0. The backend may rename symbols.
    Ok(CString::new(format!("#define {name} main0\n{text}"))?)
}

#[repr(C)]
#[derive(Debug)]
struct Translation {
    text: *mut c_char,
    success: bool,
}

/// Return Metal source or a diagnostic. Release either with xtty_shader_free.
///
/// # Safety
/// Both inputs must be valid C strings for the duration of the call.
#[unsafe(no_mangle)]
unsafe extern "C" fn xtty_shader_load(
    prefix: *const c_char,
    path: *const c_char,
) -> Translation {
    let translate = || -> Result<CString, Box<dyn std::error::Error + Send + Sync>> {
        // SAFETY: the caller lends a terminated prefix for this call.
        let prefix = unsafe { CStr::from_ptr(prefix) }.to_str()?;
        // SAFETY: the caller lends a terminated path for this call.
        let path = unsafe { CStr::from_ptr(path) };
        load(prefix, OsStr::from_bytes(path.to_bytes()))
    };
    let result = std::panic::catch_unwind(translate)
        .unwrap_or_else(|_| Err("shader translation panicked".into()));
    let success = result.is_ok();
    let text = result.unwrap_or_else(|err| {
        CString::new(err.to_string()).unwrap_or_else(|_| c"shader translation failed".into())
    });
    Translation { text: text.into_raw(), success }
}

/// # Safety
/// Pass only an unmodified, unreleased string returned by xtty_shader_load.
#[unsafe(no_mangle)]
unsafe extern "C" fn xtty_shader_free(text: *mut c_char) {
    // SAFETY: the caller returns ownership of the exact CString allocation.
    drop(unsafe { CString::from_raw(text) });
}

#[test]
fn ffi_returns_owned_source_or_diagnostic() {
    let prefix = c"layout(location = 0) out vec4 _fragColor;";
    for (prefix, path, expected) in [
        (prefix, c"tests/red.glsl", true),
        (prefix, c"", false),
        (c"\xff", c"tests/red.glsl", false),
    ] {
        // SAFETY: both arguments are static C strings.
        let result = unsafe { xtty_shader_load(prefix.as_ptr(), path.as_ptr()) };
        assert_eq!(result.success, expected);
        // SAFETY: the result string remains live until freed below.
        let bytes = unsafe { CStr::from_ptr(result.text) }.to_bytes();
        assert!(!bytes.is_empty());
        assert_eq!(bytes.starts_with(b"#define "), expected);
        // SAFETY: return the unmodified result exactly once.
        unsafe { xtty_shader_free(result.text) };
    }
}
