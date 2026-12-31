//! Run with cargo run --locked --example native_stream [-- fa].
//! Switch to an empty editor during the focus delay after approval.
use afsun::{Result, streaming::Layout, text_client::TextClient};
use std::{
    env,
    path::PathBuf,
    time::{Duration, Instant},
};

fn main() -> Result<()> {
    let layout = match env::args().nth(1).as_deref() {
        None => None,
        Some("fa") => Some(Layout::Fa),
        Some("us") => Some(Layout::Us),
        _ => return Err("expected optional layout us or fa".into()),
    };
    let runtime = env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
        .ok_or("missing runtime directory")?;
    let mut client = TextClient::connect(&runtime.join("afsun/external.sock"), None)?;
    let grant = client.open(None, layout, |code| {
        eprintln!("Compare and approve code {code} in Afsun")
    })?;
    eprintln!(
        "Focus an empty editor with layout {} within eight seconds.",
        grant["layout"]
    );
    client.wait(None, Some(Instant::now() + Duration::from_secs(8)))?;
    let chunks = if grant["layout"] == "fa" {
        ["سلام، ", "این یک ", "آزمایش است."]
    } else {
        ["A little ", "light moves ", "across the page."]
    };
    for chunk in chunks {
        client.type_and_wait(chunk)?;
    }
    client.finish()
}
