//! mw2nx setup: makes everything the installed game needs on the SD card, from your own Modern Warfare 2 disc.
//!
//! One program for Windows or Linux (x86-64), nothing else to install:
//!   1. checks your disc image (Xbox 360, version 1.0.557), then downloads Title Update 6;
//!   2. extracts the disc and the update;
//!   3. downloads Microsoft's shader compiler (dxc) and builds both shader libraries from your disc;
//!   4. lays it all out, with the pipeline lists and the bundled script mods, in
//!        <out>/atmosphere/contents/01F2D6C0A9E40000/
//!      Copy <out>/atmosphere to the root of the SD card.
//!
//! Nothing is downloaded until the disc checks out, and nothing it makes may be shared: it is derived from your disc.
//! A second run keeps what is already done (extracted files of the right size, a downloaded update and compiler, and
//! the shaders already compiled).
//!
//! Started without options it opens a window (gui.rs); with options, or on Linux without a display, it runs in the
//! terminal.
#![windows_subsystem = "windows"]
mod gui;
mod settings;
mod stfs;
mod xiso;

use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

const USAGE: &str = "usage: mw2nx-setup [--console] [--iso DISC.iso] [--out FOLDER] [--jobs N] [--no-shaders]
Without options it opens a window; with any option it runs in the terminal.
  --console     run in the terminal with the defaults
  --iso         your disc image (default: the first .iso beside this program or in iso/)
  --out         where the SD card's folders are made (default: sd/ beside this program)
  --jobs        work done at once (default: one per CPU thread)
  --no-shaders  skip the shader libraries";

const TITLE_ID: u32 = 0x41560817;
const APP_ID: &str = "01F2D6C0A9E40000";
const TU_NAME: &str = "TU_10LC20N_0000018000000.00000000001GA";
// The CoD Xenon archive at a fixed commit, as tools/install/tu6_setup.py, so the file cannot change.
const TU_URL: &str = "https://raw.githubusercontent.com/codxenon/xbox360-title-updates/\
25de2389ce214dae6159fcd45a9581cb3b640bd9/games/Call%20of%20Duty%20-%20Modern%20Warfare%202%20%28USA%2C%20Europe%29/\
TU6/TU_10LC20N_0000018000000.00000000001GA";
const TU_XEXP: [&str; 2] = ["default_mp.xexp", "default.xexp"];
const TU_FF: [&str; 3] = ["patch_mp.ff", "dlc1_ui_mp.ff", "dlc2_ui_mp.ff"];
// What TU6's patches are made against: the SHA-1 of each disc XEX's RSA signature, the digest_source in the .xexp's
// delta descriptor. Another disc passes the default_mp.xex test but the patch lands on the wrong image, and
// Multiplayer's Sys_Error then relaunches it forever (issue #2: a black screen).
const BASE_XEX_SHA1: [(&str, &str); 2] = [
    ("default_mp.xex", "f5724d3aba1cee2861c4708880c701bf6d00d2f0"),
    ("default.xex", "6ec31e8be11f4409bcbe2fea8f73076b36786438"),
];
// DXC v1.9.2609, the version the released shader libraries are built with (same output on both systems).
#[cfg(windows)]
const DXC: (&str, &str, &str) = (
    "https://github.com/microsoft/DirectXShaderCompiler/releases/download/v1.9.2609/dxc_2026_09_29.zip",
    "ad31b1fc8443175d204f77a611fdb3ef2ec42759bdc2f1167368de24a4a7e7f1",
    "bin/x64/dxc.exe",
);
#[cfg(not(windows))]
const DXC: (&str, &str, &str) = (
    "https://github.com/microsoft/DirectXShaderCompiler/releases/download/v1.9.2609/linux_dxc_2026_09_28.x86_x64.tar.gz",
    "96faadc7f5c282d2ffda49804beb4c3ee38127bc252b723234e3c5cdf7aa39a1",
    "bin/dxc",
);
const EXE: &str = std::env::consts::EXE_SUFFIX;

/// The setup's steps, as the window lists them (step()).
pub const STEPS: [&str; 8] = [
    "Check the disc",
    "Title Update 6",
    "Extract the disc",
    "Shader compiler",
    "Read the Multiplayer shaders",
    "Read the Campaign shaders",
    "Compile the shaders",
    "Write the shader libraries",
];

/// What the setup reports to the window; in the terminal it is printed instead.
pub enum Event {
    Step(usize),
    Line(String),
    Progress(String, f32),
    Failed(String),
    Done,
}

/// Set by the window: where the setup's reports go, and the context to wake to show them.
static WINDOW: OnceLock<(mpsc::Sender<Event>, eframe::egui::Context)> = OnceLock::new();
/// The terminal's last line is a progress line, to overwrite.
static PROGRESS_LINE: AtomicBool = AtomicBool::new(false);

fn emit(e: Event) -> bool {
    let Some((tx, ctx)) = WINDOW.get() else { return false };
    let _ = tx.send(e);
    ctx.request_repaint();
    true
}

macro_rules! say {
    ($($t:tt)*) => { crate::say(format!($($t)*)) };
}

macro_rules! die {
    ($($t:tt)*) => { crate::fail(format!($($t)*)) };
}

fn say(text: String) {
    if !emit(Event::Line(text.clone())) {
        if PROGRESS_LINE.swap(false, Ordering::Relaxed) {
            println!("\r{text:<79}");
        } else {
            println!("{text}");
        }
    }
}

/// A line that the next one replaces, and how far the step is (0 to 1).
fn progress(text: String, fraction: f32) {
    if !emit(Event::Progress(text.clone(), fraction)) {
        PROGRESS_LINE.store(true, Ordering::Relaxed);
        print!("\r{text}");
        let _ = io::stdout().flush();
    }
}

fn step(index: usize) {
    emit(Event::Step(index));
}

/// Stops the setup. In the window it shows the error and the setup's thread stays parked until the window closes.
fn fail(msg: String) -> ! {
    if emit(Event::Failed(msg.clone())) {
        // ponytail: parks the worker (and any scoped thread that failed) instead of unwinding every caller.
        loop {
            std::thread::park();
        }
    }
    if PROGRESS_LINE.swap(false, Ordering::Relaxed) {
        println!();
    }
    eprintln!("{msg}");
    std::process::exit(1)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn here() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_else(|| ".".into())
}

/// HTTPS that trusts Mozilla's certificates and the system's: antivirus programs and company networks that read HTTPS
/// add their own there. Not the system's alone: a new Windows only fetches many of its certificates when first used.
fn tls() -> std::sync::Arc<rustls::ClientConfig> {
    let mut roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
    rustls::ClientConfig::builder().with_root_certificates(roots).with_no_client_auth().into()
}

/// The proxy to download through: the usual environment variables, then Windows' own setting.
fn proxy() -> Option<ureq::Proxy> {
    let found = ["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"]
        .iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()));
    #[cfg(windows)]
    let found = found.or_else(|| {
        let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings";
        let out = command("reg").args(["query", key]).output().ok()?;
        windows_proxy(&String::from_utf8_lossy(&out.stdout))
    });
    ureq::Proxy::new(found?).ok()
}

/// The proxy for HTTPS in what `reg query` prints of Windows' Internet Settings: one for everything ("host:port") or
/// one per protocol ("http=host:port;https=host:port").
#[cfg(any(windows, test))]
fn windows_proxy(settings: &str) -> Option<String> {
    let value = |name: &str| {
        settings.lines().find_map(|l| {
            let mut words = l.split_whitespace();
            (words.next() == Some(name)).then(|| words.nth(1))?
        })
    };
    if value("ProxyEnable")? == "0x0" {
        return None;
    }
    let server = value("ProxyServer")?;
    let server = if server.contains('=') { server.split(';').find_map(|p| p.strip_prefix("https="))? } else { server };
    Some(server.to_string())
}

#[test]
fn windows_proxy_setting() {
    let reg = |on: &str, server: &str| {
        format!("\r\nHKEY_CURRENT_USER\\...\r\n    ProxyEnable    REG_DWORD    {on}\r\n    ProxyServer    REG_SZ    {server}\r\n")
    };
    let is = |text: String, want: Option<&str>| assert_eq!(windows_proxy(&text).as_deref(), want, "{text}");
    is(reg("0x1", "10.0.0.1:8080"), Some("10.0.0.1:8080"));
    is(reg("0x0", "10.0.0.1:8080"), None);
    is(reg("0x1", "http=a:1;https=b:2;socks=c:3"), Some("b:2"));
    is(reg("0x1", "socks=c:3"), None);
    is("    ProxyEnable    REG_DWORD    0x1\r\n".into(), None);
    is(String::new(), None);
}

/// url to dst through dst.part, with a progress line; checks sha256 when given. A slow or broken connection is tried
/// again from the start.
fn download(url: &str, dst: &Path, sha256: Option<&str>) {
    let mut agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(30))
        .timeout_read(Duration::from_secs(60))
        .tls_config(tls());
    if let Some(proxy) = proxy() {
        agent = agent.proxy(proxy);
    }
    let agent = agent.build();
    let part = dst.with_extension("part");
    let tries = 4;
    for attempt in 1..=tries {
        let result = (|| -> Result<(), Box<dyn std::error::Error>> {
            let r = agent.get(url).call()?;
            let total: u64 = r.header("Content-Length").and_then(|v| v.parse().ok()).unwrap_or(0);
            let (mut body, mut f) = (r.into_reader(), BufWriter::new(File::create(&part)?));
            let (mut buf, mut done) = (vec![0u8; 1 << 20], 0u64);
            loop {
                let n = body.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                f.write_all(&buf[..n])?;
                done += n as u64;
                let of = if total > 0 { format!(" of {} MB", total >> 20) } else { String::new() };
                progress(format!("  {} MB{of}", done >> 20), if total > 0 { done as f32 / total as f32 } else { 0.0 });
            }
            f.flush()?;
            Ok(())
        })();
        match result {
            Ok(()) => break,
            Err(e) if attempt == tries => {
                die!("cannot download {url}: {e}\ncheck the internet connection and run this again")
            }
            Err(e) => say!("  the download stopped ({e}), trying again ({} of {tries})", attempt + 1),
        }
    }
    if sha256.is_some_and(|want| hex(digest_of(&part).as_ref()) != want) {
        let _ = fs::remove_file(&part);
        die!("{}: the download is not the expected file (checksum differs)", dst.display());
    }
    fs::rename(&part, dst).unwrap_or_else(|e| die!("{}: {e}", dst.display()));
}

fn digest_of(path: &Path) -> ring::digest::Digest {
    let data = fs::read(path).unwrap_or_else(|e| die!("{}: {e}", path.display()));
    ring::digest::digest(&ring::digest::SHA256, &data)
}

/// The first .iso beside this program, in iso/ or in the current folder.
pub fn found_iso(here: &Path) -> Option<PathBuf> {
    for folder in [here.to_path_buf(), here.join("iso"), std::env::current_dir().unwrap_or_default()] {
        let Ok(dir) = fs::read_dir(&folder) else { continue };
        let mut isos: Vec<PathBuf> = dir
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("iso")))
            .collect();
        isos.sort();
        if let Some(iso) = isos.into_iter().next() {
            return Some(iso);
        }
    }
    None
}

fn check_disc(iso: &Path) {
    let wrong = (|| -> io::Result<Vec<&str>> {
        let mut x = xiso::Xiso::open(iso)?;
        let root = x.root()?;
        let find = |name: &str| root.iter().find(|e| e.name.eq_ignore_ascii_case(name)).map(|e| (e.start, e.size));
        if find("default_mp.xex").is_none() {
            die!("{}: there is no default_mp.xex on it, it is not a Modern Warfare 2 disc", iso.display());
        }
        let mut wrong = vec![];
        for (name, want) in BASE_XEX_SHA1 {
            let (start, size) = find(name).unwrap_or((0, 0));
            let head = if size > 0 { x.read(start, size.min(0x10000) as usize)? } else { vec![] };
            let security =
                if head.starts_with(b"XEX2") { u32::from_be_bytes(head[0x10..0x14].try_into().unwrap()) as usize } else { head.len() };
            let ok = head.get(security + 8..security + 8 + 0x100).is_some_and(|sig| {
                hex(ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, sig).as_ref()) == want
            });
            if !ok {
                wrong.push(name);
            }
        }
        Ok(wrong)
    })()
    .unwrap_or_else(|e| die!("cannot read the disc {}: {e}", iso.display()));
    if !wrong.is_empty() {
        die!(
            "{}: {} on this disc are not the version Title Update 6 patches (1.0.557, USA/Europe). mw2nx is built for \
             that disc only; another one starts to a black screen.",
            iso.display(),
            wrong.join(" and ")
        );
    }
}

/// Title Update 6's files by lower-case name, with their contents: a copy beside the ISO or this program, else
/// downloaded.
fn title_update(iso: &Path, here: &Path, cache: &Path) -> Vec<(String, Vec<u8>)> {
    let candidates =
        [iso.parent().unwrap_or(Path::new(".")).join(TU_NAME), here.join(TU_NAME), cache.join(TU_NAME)];
    let tu = match candidates.iter().find(|p| p.is_file()) {
        Some(tu) => {
            say!("Title Update 6: {}", tu.display());
            tu.clone()
        }
        None => {
            say!("Downloading Title Update 6 (1.6 MB)");
            download(TU_URL, &candidates[2], None);
            candidates[2].clone()
        }
    };
    let bad = || -> ! { die!("{} is not Modern Warfare 2's Title Update 6: delete it and run this again", tu.display()) };
    let mut s = stfs::Stfs::open(&tu).unwrap_or_else(|_| bad());
    let entries = s.entries().unwrap_or_else(|_| bad());
    if s.title_id != TITLE_ID {
        bad();
    }
    TU_XEXP
        .iter()
        .chain(TU_FF.iter())
        .map(|want| {
            let e = entries.iter().find(|e| !e.is_dir && e.name.eq_ignore_ascii_case(want)).unwrap_or_else(|| bad());
            (e.name.clone(), s.read(e).unwrap_or_else(|_| bad()))
        })
        .collect()
}

fn extract(iso: &Path, dst: &Path) {
    let game = dst.join("game");
    say!("Extracting the disc to {}", game.display());
    let mut last = u64::MAX;
    let n = xiso::Xiso::open(iso)
        .and_then(|mut x| {
            x.extract(&game, |rel| rel.to_lowercase().starts_with("$systemupdate/"), |done, total, rel| {
                let pct = done * 100 / total;
                if pct != last {
                    last = pct;
                    progress(format!("  {pct:3} %  {:<60}", rel.chars().take(60).collect::<String>()), pct as f32 / 100.0);
                }
            })
        })
        .unwrap_or_else(|e| die!("cannot extract {}: {e}", iso.display()));
    say!("  {n} files");
}

fn dxc(cache: &Path) -> PathBuf {
    let (url, sha, exe) = DXC;
    let folder = cache.join("dxc-1.9.2609");
    let path = exe.split('/').fold(folder.clone(), |p, s| p.join(s));
    if path.is_file() {
        return path;
    }
    let archive = cache.join(url.rsplit('/').next().unwrap());
    if !archive.is_file() {
        say!("Downloading the shader compiler (Microsoft's dxc)");
        download(url, &archive, Some(sha));
    }
    say!("Unpacking the shader compiler");
    fs::create_dir_all(&folder).unwrap_or_else(|e| die!("{}: {e}", folder.display()));
    // tar unpacks both archives: Windows 10 and later ship bsdtar, which reads zip.
    #[cfg(windows)]
    let tar = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or("C:\\Windows".into())).join("System32\\tar.exe");
    #[cfg(not(windows))]
    let tar = PathBuf::from("tar");
    run(cache.parent().unwrap(), &[tar.as_os_str(), "-xf".as_ref(), archive.as_os_str(), "-C".as_ref(), folder.as_os_str()]);
    if !path.is_file() {
        die!("{}: the shader compiler is not in the download", path.display());
    }
    make_executable(&path);
    let _ = fs::remove_file(&archive);
    path
}

fn make_executable(_path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(_path, fs::Permissions::from_mode(0o755));
    }
}

/// A command that opens no console window of its own: on Windows this program has none for it to share.
fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(program);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x08000000); // CREATE_NO_WINDOW
    c
}

/// Runs a program in the folder `dir`, with the paths inside that folder made relative to it: tar and the shader tools
/// read their arguments in Windows' code page and could not open a path with other letters in it.
fn run<S: AsRef<std::ffi::OsStr>>(dir: &Path, cmd: &[S]) -> String {
    let name = Path::new(&cmd[0]).file_name().unwrap_or_default().to_string_lossy().into_owned();
    let out = command(&cmd[0])
        .args(cmd[1..].iter().map(|a| Path::new(a).strip_prefix(dir).unwrap_or(Path::new(a))))
        .current_dir(dir)
        .output()
        .unwrap_or_else(|e| die!("cannot start {}: {e}", Path::new(&cmd[0]).display()));
    let tail = |b: &[u8]| String::from_utf8_lossy(&b[b.len().saturating_sub(2000)..]).into_owned();
    if !out.status.success() {
        die!("{name} failed ({}):\n{}{}", out.status, tail(&out.stdout), tail(&out.stderr));
    }
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// The time since t, and t restarted.
fn took(t: &mut Instant) -> String {
    let s = format!("({} s)", t.elapsed().as_secs());
    *t = Instant::now();
    s
}

fn last_line(s: &str) -> &str {
    s.trim().lines().last().unwrap_or("")
}

/// f(item) for every item, on `jobs` threads.
fn parallel<T: Sync>(jobs: usize, items: &[T], f: impl Fn(&T) + Sync) {
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..jobs.min(items.len()) {
            s.spawn(|| {
                while let Some(item) = items.get(next.fetch_add(1, Ordering::Relaxed)) {
                    f(item);
                }
            });
        }
    });
}

/// A 360 fastfile's zone, streamed to out: a signed one interleaves 8 KB of hashes every 2 MB of its zlib stream.
fn inflate(path: &Path, out: &Path) -> io::Result<()> {
    let bad = |msg: &str| io::Error::new(io::ErrorKind::InvalidData, format!("{}: {msg}", path.display()));
    let mut f = File::open(path)?;
    let len = f.metadata()?.len();
    let mut head = [0u8; 0x1D];
    f.read_exact(&mut head)?;
    if &head[..8] != b"IWffu100" && &head[..8] != b"IWff0100" {
        return Err(bad("not an Xbox 360 fastfile"));
    }
    let body = 0x1D + u32::from_be_bytes(head[0x19..0x1D].try_into().unwrap()) as u64 * 12 + 8;
    let mut tag = [0u8; 8];
    f.seek(SeekFrom::Start(body))?;
    f.read_exact(&mut tag)?;
    let mut segments = vec![];
    if &tag == b"IWffs100" {
        let mut at = body + 0x2000;
        while at + 0x2000 < len {
            at += 0x2000;
            segments.push((at, (len - at).min(0x200000)));
            at += 0x200000;
        }
    } else {
        segments.push((body, len - body));
    }
    let name = path.file_stem().unwrap().to_string_lossy();
    let mut w = BufWriter::with_capacity(1 << 20, File::create(out.join(format!("{name}.zone")))?);
    let mut z = flate2::Decompress::new(true);
    let (mut inbuf, mut outbuf, mut ended) = (vec![0u8; 1 << 20], vec![0u8; 1 << 20], false);
    'segments: for (offset, size) in segments {
        f.seek(SeekFrom::Start(offset))?;
        let mut left = size as usize;
        while left > 0 {
            let n = left.min(inbuf.len());
            f.read_exact(&mut inbuf[..n])?;
            left -= n;
            let mut input = &inbuf[..n];
            loop {
                let (before_in, before_out) = (z.total_in(), z.total_out());
                let status = z
                    .decompress(input, &mut outbuf, flate2::FlushDecompress::None)
                    .map_err(|_| bad("the fastfile is damaged"))?;
                let (consumed, produced) = ((z.total_in() - before_in) as usize, (z.total_out() - before_out) as usize);
                input = &input[consumed..];
                w.write_all(&outbuf[..produced])?;
                if status == flate2::Status::StreamEnd {
                    ended = true;
                    break 'segments;
                }
                if input.is_empty() && produced < outbuf.len() {
                    break;
                }
                if consumed == 0 && produced == 0 {
                    return Err(bad("the fastfile is damaged"));
                }
            }
        }
    }
    if !ended {
        return Err(bad("the fastfile does not decompress to its end"));
    }
    w.flush()
}

/// The front half of one shader library: zones, containers, HLSL; returns the HLSL files.
fn shader_sources(pack: &str, out: &Path, dst: &Path, work: &Path, tools: &Path, jobs: usize) -> Vec<PathBuf> {
    let list = |dir: &Path, keep: &dyn Fn(&str) -> bool| -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = fs::read_dir(dir)
            .unwrap_or_else(|e| die!("{}: {e}", dir.display()))
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(keep))
            .collect();
        v.sort();
        v
    };
    let (game, update) = (dst.join("game"), dst.join("update"));
    let zones = if pack == "mw2sp_shaders" {
        list(&game, &|f| f.ends_with(".ff") && !(f.ends_with("_mp.ff") || f.starts_with("mp_")))
    } else {
        let mut z: Vec<PathBuf> = ["code_post_gfx_mp.ff", "common_mp.ff", "ui_mp.ff"].iter().map(|f| game.join(f)).collect();
        z.extend(list(&game, &|f| f.starts_with("mp_") && f.ends_with(".ff")));
        z.extend(list(&update, &|f| f.ends_with(".ff")));
        z
    };
    say!("Building {pack} from {} fastfiles", zones.len());
    let _ = fs::remove_dir_all(work);
    let (zdir, cdir, hdir) = (work.join("zones"), work.join("containers"), work.join("hlsl"));
    fs::create_dir_all(&zdir).unwrap_or_else(|e| die!("{}: {e}", zdir.display()));
    let (done, failed, mut t) = (AtomicUsize::new(0), Mutex::new(None), Instant::now());
    parallel(jobs, &zones, |z| {
        if let Err(e) = inflate(z, &zdir) {
            *failed.lock().unwrap() = Some(e);
        }
        let n = done.fetch_add(1, Ordering::Relaxed) + 1;
        progress(format!("  unpacking: {n} of {}", zones.len()), n as f32 / zones.len() as f32);
    });
    say!("  unpacking: {0} of {0} {1}", zones.len(), took(&mut t));
    if let Some(e) = failed.into_inner().unwrap() {
        die!("{e}");
    }
    let mut cmd = vec![tools.join(format!("zone_containers{EXE}")), cdir.clone()];
    cmd.extend(list(&zdir, &|_| true));
    progress("  reading the shaders out of the zones".into(), 0.0);
    say!("  {} {}", last_line(&run(out, &cmd)), took(&mut t));
    let _ = fs::remove_dir_all(&zdir);
    let common = work.join("shader_common.h");
    fs::copy(tools.join("shader_common.h"), &common).unwrap_or_else(|e| die!("{}: {e}", common.display()));
    let hlsl_out = run(out, &[tools.join(format!("mw2_hlsl{EXE}")), cdir, hdir.clone(), common]);
    say!("  {} {}", last_line(&hlsl_out), took(&mut t));
    let mut hlsl = vec![];
    let mut stack = vec![hdir];
    while let Some(d) = stack.pop() {
        for p in list(&d, &|_| true) {
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "hlsl") {
                hlsl.push(p);
            }
        }
    }
    hlsl
}

/// Compiles each distinct HLSL file once into cache/<content hash>.spv (both libraries share about half their
/// shaders), then gives every library's spirv/ folder its files. Returns, per library, the shaders left out.
fn compile(packs: &[(PathBuf, Vec<PathBuf>)], cache: &Path, dxc_exe: &Path, jobs: usize) -> Vec<usize> {
    fs::create_dir_all(cache).unwrap_or_else(|e| die!("{}: {e}", cache.display()));
    let items: Vec<(usize, &PathBuf)> = packs.iter().enumerate().flat_map(|(i, (_, h))| h.iter().map(move |p| (i, p))).collect();
    for (work, _) in packs {
        fs::create_dir_all(work.join("spirv")).unwrap_or_else(|e| die!("{}: {e}", work.display()));
    }
    let failed: Vec<AtomicUsize> = packs.iter().map(|_| AtomicUsize::new(0)).collect();
    let (done, compiled, mut t) = (AtomicUsize::new(0), AtomicUsize::new(0), Instant::now());
    parallel(jobs, &items, |&(i, hlsl)| {
        let stem = hlsl.file_stem().unwrap().to_string_lossy();
        let vertex = stem.starts_with("v_");
        let source = fs::read(hlsl).unwrap_or_else(|e| die!("{}: {e}", hlsl.display()));
        let key = hex(&ring::digest::digest(&ring::digest::SHA256, &source).as_ref()[..16]);
        let spv = cache.join(format!("{key}_{}.spv", if vertex { "v" } else { "p" }));
        if !spv.is_file() {
            let part = cache.join(format!("{key}.{i}.{stem}.part"));
            let stage: &[&str] = if vertex { &["-T", "vs_6_6", "-fvk-invert-y"] } else { &["-T", "ps_6_6"] };
            let ok = command(dxc_exe)
                .arg("-spirv")
                .args(stage)
                .args(["-E", "main", "-HV", "2021", "-fspv-target-env=vulkan1.2", "-fvk-use-dx-layout", "-Fo"])
                .arg(&part)
                .arg(hlsl)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            if ok && fs::rename(&part, &spv).is_ok() {
                compiled.fetch_add(1, Ordering::Relaxed);
            }
            let _ = fs::remove_file(&part);
        }
        let to = packs[i].0.join("spirv").join(format!("{stem}.spv"));
        if !spv.is_file() || (fs::hard_link(&spv, &to).is_err() && fs::copy(&spv, &to).is_err()) {
            failed[i].fetch_add(1, Ordering::Relaxed);
        }
        let n = done.fetch_add(1, Ordering::Relaxed) + 1;
        if n % 100 == 0 || n == items.len() {
            progress(format!("  dxc: {n} of {}", items.len()), n as f32 / items.len() as f32);
        }
    });
    say!("  dxc: {0} of {0} {1}", items.len(), took(&mut t));
    say!("  dxc: {} compiled now, the rest shared or compiled before", compiled.into_inner());
    failed.into_iter().map(AtomicUsize::into_inner).collect()
}

/// dst/<pack>.spvpack and .spvidx for both libraries from the fastfiles in dst/game and dst/update, as
/// tools/mw2shaders/build_mw2mp_shaders.sh builds them. mw2mp: the multiplayer's zones; mw2sp: every other one.
fn shaders(dst: &Path, work: &Path, tools: &Path, dxc_exe: &Path, jobs: usize) {
    let names = ["mw2mp_shaders", "mw2sp_shaders"];
    let out = work.parent().unwrap(); // dst is in it too
    let packs: Vec<(PathBuf, Vec<PathBuf>)> = names
        .iter()
        .enumerate()
        .map(|(i, p)| {
            step(4 + i);
            (work.join(p), shader_sources(p, out, dst, &work.join(p), tools, jobs))
        })
        .collect();
    step(6);
    let failed = compile(&packs, &work.join("spv"), dxc_exe, jobs);
    step(7);
    let pack_exe = tools.join(format!("mw2_pack{EXE}"));
    for (i, (((w, hlsl), name), failed)) in packs.iter().zip(names).zip(failed).enumerate() {
        progress(format!("  {name}"), i as f32 / 2.0);
        say!("{name}: {} shaders, {failed} left out (the game draws without them)", hlsl.len() - failed);
        let (spvpack, spvidx) = (dst.join(format!("{name}.spvpack")), dst.join(format!("{name}.spvidx")));
        let part = dst.join(format!("{name}.spvpack.part"));
        let _ = fs::remove_file(&part); // left by a stopped run: mw2_pack does not overwrite
        run(out, &[pack_exe.as_os_str(), w.join("containers").as_os_str(), w.join("spirv").as_os_str(), part.as_os_str()]);
        fs::rename(&part, &spvpack).unwrap_or_else(|e| die!("{}: {e}", spvpack.display()));
        run(out, &[pack_exe.as_os_str(), "--index".as_ref(), spvpack.as_os_str(), spvidx.as_os_str()]);
        let size = fs::metadata(&spvpack).map_or(0, |m| m.len());
        say!("  {} ({} MB)", spvpack.display(), size >> 20);
    }
    let _ = fs::remove_dir_all(work);
}

/// Builds both libraries from files already extracted: MW2NX_GAME_DIR holds game/ and update/ (the libraries are
/// written there), MW2NX_TOOLS the kit's bin/<os>/, MW2NX_DXC the compiler.
/// cargo test --release -- --ignored --nocapture
#[test]
#[ignore = "needs extracted game files"]
fn shader_libraries() {
    let env = |k: &str| PathBuf::from(std::env::var_os(k).unwrap_or_else(|| panic!("set {k}")));
    let dir = env("MW2NX_GAME_DIR");
    let jobs = std::thread::available_parallelism().map_or(2, |n| n.get());
    shaders(&dir, &dir.join("work"), &env("MW2NX_TOOLS"), &env("MW2NX_DXC"), jobs);
}

fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for e in fs::read_dir(from)? {
        let e = e?;
        if e.file_type()?.is_dir() {
            copy_tree(&e.path(), &to.join(e.file_name()))?;
        } else {
            fs::copy(e.path(), to.join(e.file_name()))?;
        }
    }
    Ok(())
}

/// The whole setup: what main runs in the terminal and the window runs on its own thread.
fn setup(here: &Path, iso: &Path, out: &Path, jobs: usize, no_shaders: bool) {
    step(0);
    if !iso.is_file() {
        die!("no disc image at {}", iso.display());
    }
    say!("Checking the disc: {}", iso.display());
    check_disc(iso);
    let cache = out.join("cache");
    fs::create_dir_all(&cache).unwrap_or_else(|e| die!("{}: {e}", cache.display()));
    step(1);
    let tu = title_update(iso, here, &cache);

    step(2);
    let dst = out.join("atmosphere").join("contents").join(APP_ID);
    extract(iso, &dst);
    fs::create_dir_all(dst.join("update")).unwrap_or_else(|e| die!("{e}"));
    for (name, data) in &tu {
        let folder = if name.to_lowercase().ends_with(".xexp") { "game" } else { "update" };
        fs::write(dst.join(folder).join(name), data).unwrap_or_else(|e| die!("{name}: {e}"));
    }
    drop(tu);
    say!("Title Update 6 written to game/ and update/");

    // Shipped with the port, no game data: the Campaign's pipeline lists and the bundled script mods.
    for to in ["pipelines", "mods"] {
        copy_tree(&here.join(to), &dst.join(to)).unwrap_or_else(|e| die!("{to}: {e}"));
    }
    say!("pipelines/ and mods/ copied");

    if !no_shaders {
        step(3);
        let tools = here.join("bin").join(std::env::consts::OS);
        for f in ["zone_containers", "mw2_hlsl", "mw2_pack"] {
            make_executable(&tools.join(f)); // a zip unpacked without its file modes
        }
        shaders(&dst, &out.join("work"), &tools, &dxc(&cache), jobs);
    }
    if !emit(Event::Done) {
        println!();
        println!("Done. Copy {} to the root of your SD card (merge with the folder", out.join("atmosphere").display());
        println!("already there), install the NSP and start Call of Duty: Modern Warfare 2 from the HOME menu.");
        println!("These files come from your disc: never share them.");
    }
}

fn main() {
    let here = here();
    let jobs = std::thread::available_parallelism().map_or(2, |n| n.get());
    if std::env::args_os().len() == 1 {
        #[cfg(not(windows))]
        let has_display = std::env::var_os("DISPLAY").is_some() || std::env::var_os("WAYLAND_DISPLAY").is_some();
        #[cfg(windows)]
        let has_display = true;
        if has_display {
            // winit panics when a system library it loads at run time is missing (libxkbcommon-x11 on X11).
            let window = std::panic::catch_unwind(|| gui::run(here.clone(), jobs))
                .unwrap_or_else(|_| Err(eframe::Error::AppCreation("a library it needs is missing".into())));
            match window {
                Ok(()) => return,
                Err(e) => {
                    #[cfg(windows)]
                    {
                        rfd::MessageDialog::new()
                            .set_level(rfd::MessageLevel::Error)
                            .set_title("mw2nx setup")
                            .set_description(format!(
                                "The window cannot open ({e}).\n\nRun mw2nx-setup.exe --console from a terminal instead."
                            ))
                            .show();
                        return;
                    }
                    #[cfg(not(windows))]
                    eprintln!("the window cannot open ({e}): running in the terminal");
                }
            }
        }
    }
    #[cfg(windows)]
    {
        // A window program has no console of its own: write to the terminal that started it.
        unsafe extern "system" {
            fn AttachConsole(process: u32) -> i32;
        }
        unsafe { AttachConsole(u32::MAX) };
    }

    let (mut iso, mut out, mut no_shaders, mut jobs) = (None, here.join("sd"), false, jobs);
    let mut args = std::env::args_os().skip(1);
    while let Some(a) = args.next() {
        let mut value = || args.next().unwrap_or_else(|| die!("{} needs a value\n{USAGE}", a.to_string_lossy()));
        match a.to_str() {
            Some("--console") => {}
            Some("--iso") => iso = Some(PathBuf::from(value())),
            Some("--out") => out = PathBuf::from(value()),
            Some("--jobs") => jobs = value().to_str().and_then(|v| v.parse().ok()).filter(|&n| n > 0).unwrap_or_else(|| die!("--jobs needs a number")),
            Some("--no-shaders") => no_shaders = true,
            Some("-h" | "--help") => {
                println!("{USAGE}");
                return;
            }
            _ => die!("unknown argument {}\n{USAGE}", a.to_string_lossy()),
        }
    }
    let iso = iso.or_else(|| found_iso(&here)).unwrap_or_else(|| {
        print!("Path to your Modern Warfare 2 disc image (.iso): ");
        let _ = io::stdout().flush();
        let mut line = String::new();
        let _ = io::stdin().read_line(&mut line);
        PathBuf::from(line.trim().trim_matches('"'))
    });
    setup(&here, &iso, &out, jobs, no_shaders);
}
