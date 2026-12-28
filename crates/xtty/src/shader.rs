//! Translates one ShaderToy fragment for the private engine's Metal pipeline.
use std::ffi::CString;
use std::fs::File;
use std::io::Read;

use naga::{ResourceBinding, ShaderStage, back::msl, front::glsl, valid};
use xtty_engine::{Animation, Effect, SHADER_PREFIX};

pub(super) const FILE: &str = "--shader";
pub(super) const ANIMATION: &str = "--shader-animation";
pub(super) const MODES: [(&str, Animation); 3] = [
    ("false", Animation::Off),
    ("true", Animation::Focused),
    ("always", Animation::Always),
];

pub(super) fn usage() -> String {
    let modes = MODES.map(|(name, _)| name).join("|");
    format!("[{ANIMATION} {modes}] [{FILE} FILE.glsl]")
}

pub(super) fn load(path: &str) -> Result<Effect, Box<dyn std::error::Error>> {
    const LIMIT: usize = 4 * 1024 * 1024;
    let mut shader = String::new();
    File::open(path)?.take((LIMIT + 1) as u64).read_to_string(&mut shader)?;
    if shader.len() > LIMIT {
        return Err("shader exceeds 4 MiB".into());
    }
    // Naga needs callees before callers. Keep main after the user's helpers.
    let source = format!(
        "#version 450 core\n#define GHOSTTY_SPLIT_SAMPLER 1\n{SHADER_PREFIX}\n{shader}\n\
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
    Ok(Effect::Metal(CString::new(format!("#define {name} main0\n{text}"))?))
}
