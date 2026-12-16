//! Regenerate checked-in plugin skills from the installer's source of truth.
use std::{fs, path::Path};
use vox_core::EmbeddedTemplates;

fn main() -> std::io::Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/vox/skills");
    for (name, content) in EmbeddedTemplates::skills(Path::new("vox")) {
        let folder = root.join(name);
        fs::create_dir_all(&folder)?;
        fs::write(folder.join("SKILL.md"), content)?;
    }
    Ok(())
}
