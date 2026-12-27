//! Interactive paging for long human-readable reports.
use std::io::{self, Write};
use std::process::{Command, Stdio};

use crate::Streams;

pub(crate) fn write(
    streams: &mut Streams<'_>,
    no_input: bool,
    render: impl FnOnce(&mut dyn Write) -> io::Result<()>,
) -> io::Result<()> {
    if no_input || !streams.stdin_is_tty || !streams.stdout_is_tty {
        return render(streams.out);
    }
    let mut text = Vec::new();
    render(&mut text)?;
    if text.iter().filter(|&&b| b == b'\n').count() > 24 && page(&text)? {
        return Ok(());
    }
    streams.out.write_all(&text)
}

// Keep pagination out of pipes and machine formats. Fall back to stdout
// when less is unavailable, including on a stock Windows installation.
fn page(text: &[u8]) -> io::Result<bool> {
    let mut command = match std::env::var("PAGER") {
        Ok(pager) if pager.is_empty() || pager == "cat" => return Ok(false),
        Ok(pager) => Command::new(pager),
        Err(_) => Command::new("less"),
    };
    if command.get_program() == "less" {
        command.arg("-FIRX");
    }
    let Ok(mut child) = command.stdin(Stdio::piped()).spawn() else {
        return Ok(false);
    };
    let result = child.stdin.take().map(|mut input| input.write_all(text));
    let status = child.wait()?;
    if let Some(Err(e)) = result
        && e.kind() != io::ErrorKind::BrokenPipe
    {
        return Err(e);
    }
    Ok(status.success())
}
