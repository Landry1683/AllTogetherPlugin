#[path = "../build_support/windows_resource.rs"]
mod windows_resource;

fn main() {
    windows_resource::embed_logo_and_version(
        windows_resource::ResourceKind::Cdylib,
        "AllTogetherPlugin VST3/CLAP host plugin",
        "AllTogetherPlugin.vst3",
    );
}
