use xtty_engine::Animation;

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
