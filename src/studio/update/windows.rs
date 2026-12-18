//! Windows keeps a running executable mapped. A signed copy of Studio in
//! the download folder waits for the original process to finish saving
//! its session and exit. Only Setup itself may request elevation.
//! See packaging/windows/installer.iss for the cached recovery installer.
use super::*;
use std::ffi::OsString;
use std::fs;
use std::os::windows::ffi::OsStringExt;
use std::ptr::null_mut;
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime};
use windows_sys::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
use windows_sys::Win32::System::{Registry::*, Threading::*};

mod trust;

pub(crate) const HELPER: &str = "--finish-windows-update";
const CACHE: &str = "ZigZag-setup.exe";
const SETUP: &str = "update.exe";
const BACKUP: &str = "previous.exe";
const WORKER: &str = "relaunch.exe";
const WATCH: &str = "ZIGZAG_WATCH_STARTUP";
const ERROR: &str = "install-error";

#[derive(Clone, Copy, PartialEq, Debug)]
enum Scope {
    User,
    Machine,
}

impl Scope {
    fn arg(self) -> &'static str {
        match self {
            Self::User => "/CURRENTUSER",
            Self::Machine => "/ALLUSERS",
        }
    }

    fn registered(self) -> Option<Install> {
        let root = match self {
            Self::User => HKEY_CURRENT_USER,
            Self::Machine => HKEY_LOCAL_MACHINE,
        };
        let mut buf = vec![0u16; 32768];
        let mut size = (buf.len() * 2) as u32;
        // SAFETY: the registry strings are NUL-terminated, buf holds size bytes.
        let status = unsafe {
            RegGetValueW(
                root,
                windows_sys::w!(
                    r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{8A3F5864-AD0F-4B12-B0E0-D922FDFD53E9}_is1"
                ),
                windows_sys::w!("InstallLocation"),
                RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY,
                null_mut(),
                buf.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if status != 0 {
            return None;
        }
        let dir = PathBuf::from(OsString::from_wide(
            &buf[..buf.iter().position(|c| *c == 0)?],
        ));
        let home = PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
            .join("ZigZag")
            .join("Updates")
            .join(&self.arg()[1..]);
        if !dir.is_absolute() || !home.is_absolute() || !dir.join(CACHE).is_file() {
            return None;
        }
        Some(Install {
            scope: self,
            dir,
            home,
        })
    }
}

pub(super) struct Install {
    scope: Scope,
    dir: PathBuf,
    home: PathBuf,
}

impl Install {
    fn app(&self) -> PathBuf {
        self.dir.join("ZigZag.exe")
    }

    fn state(&self) -> PathBuf {
        // Allows the same skip, failed-download and rollback notes as macOS.
        self.home.join("ZigZag.exe")
    }

    fn keep(&self) -> PathBuf {
        kept_dir(&self.state()).unwrap()
    }

    fn note(&self, name: &str, v: Version) -> std::io::Result<()> {
        fs::create_dir_all(self.keep())?;
        fs::write(self.keep().join(name), version_name(v))
    }

    fn stage(&self, v: Version) -> PathBuf {
        self.home.join(version_name(v))
    }

    fn setup(&self, file: &Path) -> Command {
        let mut cmd = Command::new(file);
        cmd.current_dir(&self.dir)
            .args([
                self.scope.arg(),
                "/SP-",
                "/VERYSILENT",
                "/SUPPRESSMSGBOXES",
                "/NORESTART",
                "/RESTARTEXITCODE=3010",
                "/NOCLOSEAPPLICATIONS",
                "/NORESTARTAPPLICATIONS",
                "/ZIGZAGUPDATE=1",
            ])
            .arg(format!("/DIR={}", self.dir.display()))
            .stdin(Stdio::null());
        cmd
    }
}

pub(super) fn installed() -> Option<&'static Install> {
    static INSTALL: OnceLock<Option<Install>> = OnceLock::new();
    INSTALL
        .get_or_init(|| {
            if !crate::about::ONLINE {
                return None;
            }
            let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
            [Scope::User, Scope::Machine]
                .into_iter()
                .filter_map(Scope::registered)
                .find(|i| i.app().canonicalize().ok().as_ref() == Some(&exe))
        })
        .as_ref()
}

pub(super) fn skip(v: Version) {
    if let Some(i) = installed() {
        let _ = i.note(SKIP, v);
    }
}

pub(super) fn failed(v: Version) {
    if let Some(i) = installed() {
        note_failed(&i.state(), v, SystemTime::now());
    }
}

/// The copy the helper watches found ZigZag open already and handed over
/// to it: someone opened it by hand while Setup ran, with nothing on the
/// screen to say so. That copy is the new version (Setup stops at a
/// program that's running, so an old one would have kept it from getting
/// this far), and it's open: say so as a first window would, or the
/// helper would take this clean exit for a start that failed and put the
/// old version back over it.
pub(crate) fn handed_over() {
    if std::env::var(WATCH).ok().as_deref() == Some(env!("CARGO_PKG_VERSION"))
        && let Some(i) = installed()
    {
        let _ = fs::remove_file(i.stage(this_version()).join(PENDING));
    }
}

pub(super) fn settle(u: &mut Updater) {
    let Some(i) = installed() else { return };
    if std::env::var(WATCH).ok().as_deref() == Some(env!("CARGO_PKG_VERSION")) {
        let _ = fs::remove_file(i.stage(this_version()).join(PENDING));
    }
    if let Some(v) = noted(&i.state(), PUT_BACK) {
        let _ = i.note(SKIP, v);
        let _ = fs::remove_file(i.keep().join(PUT_BACK));
        u.show(Status::PutBack(v));
        u.open = true;
    } else if let Some(v) = noted(&i.state(), ERROR) {
        let _ = fs::remove_file(i.keep().join(ERROR));
        u.show(Status::Failed {
            release: Some(Release {
                version: v,
                page: DOWNLOAD_PAGE.into(),
                notes: String::new(),
                asset: None,
                sums: None,
            }),
            why: tr(
                "Windows couldn't finish the update. Close other copies of ZigZag and try again.",
            )
            .into(),
        });
        u.open = true;
    }
    u.skip = noted(&i.state(), SKIP).filter(|v| *v > this_version());
    if let Ok(mut f) = u.auto_failed.lock() {
        *f = failed_lately(&i.state(), SystemTime::now());
    }
    // Recheck the release feed before reusing a staged installer. The user
    // may have quit between the download and relaunch, or it may be withdrawn.
    std::thread::spawn(move || {
        for item in fs::read_dir(&i.home).into_iter().flatten().flatten() {
            if let Some(v) = item.file_name().to_str().and_then(parse_version)
                && i.stage(v) == item.path()
                && !item.path().join(PENDING).exists()
                && item
                    .metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|age| age > KEEP_FOR)
            {
                clear_stage(&item.path());
            }
        }
    });
}

fn invalid() -> String {
    by_hand(tr(
        "The update isn't signed by ZigZag's developer, so it wasn't installed.",
    ))
}

fn unavailable() -> String {
    by_hand(tr(
        "This release doesn't have a download ZigZag can install by itself.",
    ))
}

fn io_error(e: std::io::Error) -> String {
    tr!("Couldn't copy the update into place ({error}).", error = e)
}

pub(super) fn prepare(
    r: &Release,
    got: &dyn Fn(u64),
    cancelled: &dyn Fn() -> bool,
) -> Result<PathBuf, String> {
    let i = installed().ok_or_else(unavailable)?;
    if r.version <= this_version() {
        return Err(unavailable());
    }
    let id = trust::studio(&i.app(), this_version()).ok_or_else(invalid)?;
    stage_release(i, r, &id, got, cancelled)
}

fn stage_release(
    i: &Install,
    r: &Release,
    id: &str,
    got: &dyn Fn(u64),
    cancelled: &dyn Fn() -> bool,
) -> Result<PathBuf, String> {
    let (Some(asset), Some(sums)) = (&r.asset, &r.sums) else {
        return Err(unavailable());
    };
    let stage = i.stage(r.version);
    fs::create_dir_all(&stage).map_err(io_error)?;
    let setup = stage.join(SETUP);
    let marker = stage.join(READY);
    if cancelled() {
        return Err(CANCELLED.into());
    }
    // A rebuilt release may have the same version and a different installer.
    // A local ready marker alone isn't evidence it's still the published one.
    if let Ok(sum) = fs::read_to_string(&marker)
        && listed_checksum(asset, sums)? == sum
        && trust::installer(&setup, r.version, id, Some(&sum)).is_some()
    {
        return if cancelled() {
            Err(CANCELLED.into())
        } else {
            Ok(stage)
        };
    }
    let _ = fs::remove_file(&marker);
    let part = stage.join(format!("{}.part.exe", std::process::id()));
    let result = (|| {
        let listed = download(asset, sums, &part, got, cancelled)?;
        trust::installer(&part, r.version, id, Some(&listed)).ok_or_else(invalid)?;
        if cancelled() {
            return Err(CANCELLED.into());
        }
        fs::rename(&part, &setup).map_err(io_error)?;
        fs::write(&marker, listed).map_err(io_error)?;
        Ok(stage)
    })();
    let _ = fs::remove_file(part);
    result
}

fn available_files(i: &Install) -> bool {
    // Never let Restart Manager close another document window or an MCP job.
    ["zigzag-cli.exe", "zigzag-mcp.exe"].iter().all(|name| {
        let path = i.dir.join(name);
        !path.exists() || fs::OpenOptions::new().write(true).open(path).is_ok()
    })
}

// Only one update can be in progress. Keep the verified helper's handle
// until the UI confirms that it can safely close every document.
static WAITING: Mutex<Option<(std::process::Child, Release)>> = Mutex::new(None);

pub(super) fn before_quit(save: impl FnOnce() -> bool) -> Result<(), Status> {
    let Some((mut child, release)) = WAITING.lock().unwrap().take() else {
        return Ok(());
    };
    let why = if !save() {
        // Setup cannot have started: the helper is waiting on this process.
        let _ = child.kill();
        let _ = child.wait();
        tr("ZigZag couldn't keep your unsaved changes. Save your documents and try again.")
    } else if matches!(child.try_wait(), Ok(None)) {
        return Ok(());
    } else {
        tr("Windows couldn't finish the update. Close other copies of ZigZag and try again.")
    };
    Err(Status::Failed {
        release: Some(release),
        why: why.into(),
    })
}

pub(super) fn relaunch(stage: &Path, release: &Release) -> Result<bool, String> {
    let version = release.version;
    let i = installed().ok_or_else(unavailable)?;
    if version <= this_version() || stage != i.stage(version) {
        return Err(unavailable());
    }
    if i.scope == Scope::User && !available_files(i) {
        return Err(tr("Close the ZigZag command line and MCP bridge before updating.").into());
    }
    let id = trust::studio(&i.app(), this_version()).ok_or_else(invalid)?;
    let worker = stage.join(WORKER);
    fs::copy(i.dir.join(CACHE), stage.join(BACKUP)).map_err(io_error)?;
    fs::copy(i.app(), &worker).map_err(io_error)?;
    let _locked = trust::lock(&worker).map_err(io_error)?;
    if trust::studio(&worker, this_version()).as_deref() != Some(&id) {
        return Err(invalid());
    }
    let mut child = Command::new(worker)
        .arg(HELPER)
        .arg(std::process::id().to_string())
        .arg(i.scope.arg())
        .arg(version_name(version))
        .current_dir(&i.dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(io_error)?;
    // Only quit after the helper holds the parent handle and both signed
    // installers. A failed preflight leaves the live editor alone.
    let mut pipe = child.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut ack = [0u8; 2];
        let _ = tx.send(std::io::Read::read_exact(&mut pipe, &mut ack).is_ok() && ack == *b"1\n");
    });
    if rx.recv_timeout(Duration::from_secs(90)) != Ok(true) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(by_hand(tr(
            "ZigZag couldn't verify the update and the recovery installer.",
        )));
    }
    *WAITING.lock().unwrap() = Some((child, release.clone()));
    Ok(true)
}

/// The helper only accepts a registered installation and the staging directory
/// it was started from. Never take an executable path from a command line.
pub(crate) fn finish() -> i32 {
    if crate::about::OFFICIAL && helper().is_some() {
        0
    } else {
        1
    }
}

fn helper() -> Option<()> {
    let mut args = std::env::args_os().skip(2);
    let pid = args.next()?.to_str()?.parse::<u32>().ok()?;
    let scope = args.next()?;
    let i = [Scope::User, Scope::Machine]
        .into_iter()
        .find(|s| scope == s.arg())?
        .registered()?;
    let v = parse_version(args.next()?.to_str()?)?;
    let stage = i.stage(v);
    let exe = std::env::current_exe().ok()?;
    if args.next().is_some()
        || v <= this_version()
        || exe.canonicalize().ok()? != stage.join(WORKER).canonicalize().ok()?
    {
        return None;
    }
    let id = trust::studio(&exe, this_version())?;
    if trust::studio(&i.app(), this_version())? != id {
        return None;
    }
    let sum = fs::read_to_string(stage.join(READY)).ok()?;
    let _setup = trust::installer(&stage.join(SETUP), v, &id, Some(&sum))?;
    let _backup = trust::installer(&stage.join(BACKUP), this_version(), &id, None)?;
    match wait_for_exit(pid, std::io::stdout()) {
        Left::Clean => {}
        // Nothing is installed over an editor that crashed as it closed.
        // It opens again (its session was kept before it quit) and says
        // the update wasn't installed, rather than being gone without a word.
        Left::Crashed => {
            let _ = i.note(ERROR, v);
            let _ = Command::new(i.app())
                .current_dir(&i.dir)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
            return None;
        }
        Left::Not => return None,
    }
    let job = Upgrade {
        install: &i,
        stage: &stage,
        old: this_version(),
        new: v,
        profile: &id,
    };
    if !job.run(|watch| job.open(watch)) {
        // Neither copy is usable. Keep both installers and give the user a
        // recovery path even if Studio can no longer open to report it.
        use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW};
        let msg: Vec<u16> = tr!(
            "ZigZag couldn't reopen after the update. Run the previous installer at {path}",
            path = stage.join(BACKUP).display()
        )
        .encode_utf16()
        .chain([0])
        .collect();
        // SAFETY: both strings are NUL-terminated for the call.
        unsafe {
            MessageBoxW(
                null_mut(),
                msg.as_ptr(),
                windows_sys::w!("ZigZag"),
                MB_ICONERROR,
            )
        };
        return None;
    }
    Some(())
}

/// How the editor the helper waited for left.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Left {
    /// It quit as asked: the update goes in.
    Clean,
    /// It exited with an error.
    Crashed,
    /// It didn't, in the time given, or it couldn't be watched.
    Not,
}

fn wait_for_exit(pid: u32, mut ready: impl std::io::Write) -> Left {
    // SAFETY: the handle is held until after reading the exit code, then
    // closed even if the parent abandoned the handshake.
    unsafe {
        let parent = OpenProcess(
            PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
            0,
            pid,
        );
        if parent.is_null() {
            return Left::Not;
        }
        // If the editor crashed during shutdown, preserve the old install.
        let mut code = 1;
        let gone = ready.write_all(b"1\n").is_ok()
            && ready.flush().is_ok()
            && WaitForSingleObject(parent, 120_000) == WAIT_OBJECT_0
            && GetExitCodeProcess(parent, &mut code) != 0;
        CloseHandle(parent);
        match (gone, code) {
            (true, 0) => Left::Clean,
            (true, _) => Left::Crashed,
            (false, _) => Left::Not,
        }
    }
}

struct Upgrade<'a> {
    install: &'a Install,
    stage: &'a Path,
    old: Version,
    new: Version,
    profile: &'a str,
}

impl Upgrade<'_> {
    fn install(&self, package: &str) -> bool {
        self.install
            .setup(&self.stage.join(package))
            .status()
            .is_ok_and(|s| s.success())
    }

    fn healthy(&self, version: Version) -> bool {
        let app = self.install.app();
        if trust::studio(&app, version).as_deref() != Some(self.profile) {
            return false;
        }
        let Ok(mut check) = Command::new(&app)
            .current_dir(&self.install.dir)
            .arg(SELF_CHECK)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            return false;
        };
        let start = Instant::now();
        while start.elapsed() < SELF_CHECK_WAIT {
            match check.try_wait() {
                Ok(Some(s)) => {
                    let mut said = String::new();
                    if let Some(mut out) = check.stdout.take() {
                        let _ = std::io::Read::read_to_string(&mut out, &mut said);
                    }
                    return s.success()
                        && said.trim() == format!("{SELF_CHECK_OK} {}", version_name(version));
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(100)),
                Err(_) => break,
            }
        }
        let _ = check.kill();
        let _ = check.wait();
        false
    }

    fn open(&self, watch: bool) -> bool {
        self.launch(Command::new(self.install.app()), watch)
    }

    fn launch(&self, mut cmd: Command, watch: bool) -> bool {
        cmd.current_dir(&self.install.dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let pending = self.stage.join(PENDING);
        if watch {
            if fs::write(&pending, version_name(self.new)).is_err() {
                return false;
            }
            cmd.env(WATCH, version_name(self.new));
        }
        let Ok(mut child) = cmd.spawn() else {
            return false;
        };
        if !watch {
            return true;
        }
        // Only roll back a process that actually exited without drawing a
        // frame. Never kill an editor that's still loading a large session.
        let start = Instant::now();
        while start.elapsed().as_secs() < OPENS_WITHIN.into() {
            if !pending.exists() {
                return true;
            }
            match child.try_wait() {
                Ok(Some(_)) => return !pending.exists(),
                Ok(None) => std::thread::sleep(Duration::from_millis(200)),
                Err(_) => break,
            }
        }
        let _ = fs::remove_file(pending);
        true
    }

    fn run(&self, open: impl Fn(bool) -> bool) -> bool {
        let i = self.install;
        let installed = self.install(SETUP);
        if installed && self.healthy(self.new) && open(true) {
            return true;
        }
        let _ = fs::remove_file(self.stage.join(PENDING));
        let _ = fs::remove_file(self.stage.join(READY));
        note_failed(&i.state(), self.new, SystemTime::now());
        if !installed && self.healthy(self.old) {
            // A cancelled UAC prompt or an in-use file. Don't ask again.
            let _ = i.note(ERROR, self.new);
            return open(false);
        }
        if self.install(BACKUP) && self.healthy(self.old) {
            let _ = i.note(PUT_BACK, self.new);
            return open(false);
        }
        // Setup stopped part-way with the new program already in place
        // (another of ZigZag's files was in use), and the old one can't be
        // put back over it for the same reason. The new one runs: it opens,
        // and says the update didn't finish, rather than nothing opening.
        if !installed && self.healthy(self.new) {
            let _ = i.note(ERROR, self.new);
            return open(false);
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installs_in_the_existing_scope_and_directory() {
        assert!(installed().is_none(), "never update a test binary");
        for scope in [Scope::User, Scope::Machine] {
            let i = Install {
                scope,
                dir: PathBuf::from(r"C:\Apps with spaces\ZigZag"),
                home: PathBuf::new(),
            };
            let cmd = i.setup(Path::new(SETUP));
            let args: Vec<_> = cmd.get_args().map(|a| a.to_str().unwrap()).collect();
            assert_eq!(args.contains(&"/ALLUSERS"), scope == Scope::Machine);
            assert_eq!(args.contains(&"/CURRENTUSER"), scope == Scope::User);
            for arg in [
                r"/DIR=C:\Apps with spaces\ZigZag",
                "/NORESTART",
                "/VERYSILENT",
                "/NOCLOSEAPPLICATIONS",
                "/ZIGZAGUPDATE=1",
            ] {
                assert!(args.contains(&arg));
            }
        }
    }

    #[test]
    fn unsigned_binaries_are_not_updates() {
        let exe = std::env::current_exe().unwrap();
        assert!(trust::studio(&exe, this_version()).is_none());
        assert!(trust::installer(&exe, this_version(), "", None).is_none());
    }

    #[test]
    fn a_failed_save_stops_the_waiting_helper() {
        // Hold a child on a pipe in place of a helper waiting on the editor.
        let child = Command::new("cmd.exe")
            .args(["/D", "/C", "set /p answer="])
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let release = Release {
            version: [99, 0, 0],
            page: String::new(),
            notes: String::new(),
            asset: None,
            sums: None,
        };
        *WAITING.lock().unwrap() = Some((child, release.clone()));
        let Err(Status::Failed {
            release: Some(r),
            why,
        }) = before_quit(|| false)
        else {
            panic!("a failed session write must leave the editor open");
        };
        assert_eq!(r, release);
        assert!(why.contains("unsaved"));
        assert!(WAITING.lock().unwrap().is_none());
    }

    #[test]
    fn an_abnormal_exit_aborts_the_update() {
        let mut parent = Command::new("cmd.exe")
            .args(["/D", "/C", "exit 42"])
            .spawn()
            .unwrap();
        let mut ack = vec![];
        assert_eq!(wait_for_exit(parent.id(), &mut ack), Left::Crashed);
        assert_eq!(parent.wait().unwrap().code(), Some(42));
        assert_eq!(ack, b"1\n");
    }

    // Run with packaging/windows/test-update.ps1. Two historical signed
    // releases exercise certificate rotation without a test signing key.
    fn fixtures() -> PathBuf {
        PathBuf::from(std::env::var_os("ZIGZAG_TEST_RELEASES").unwrap())
    }

    #[test]
    #[ignore = "needs two signed Windows releases"]
    fn signed_windows_releases() {
        let mut profile = None;
        for v in [[0, 1, 24], [0, 1, 25]] {
            let version = version_name(v);
            let root = fixtures().join(format!("v{version}"));
            let name = format!("ZigZag-{version}-x86_64-windows");
            let exe = root.join(&name).join("ZigZag.exe");
            let signer = trust::studio(&exe, v).expect("signed Studio");
            assert_eq!(&signer, profile.get_or_insert(signer.clone()));
            let name = format!("{name}-setup.exe");
            let setup = root.join(&name);
            let sum = sum_for(
                &fs::read_to_string(root.join("SHA256SUMS-windows.txt")).unwrap(),
                &name,
            )
            .unwrap();
            let _guard =
                trust::installer(&setup, v, &signer, Some(&sum)).expect("signed installer");
            assert!(trust::installer(&setup, v, &signer, Some(&"0".repeat(64))).is_none());
            assert!(trust::installer(&setup, v, "different signer", None).is_none());
            assert!(trust::installer(&setup, [9, 9, 9], &signer, None).is_none());
            assert!(trust::installer(&exe, v, &signer, None).is_none());
            assert!(fs::OpenOptions::new().write(true).open(&setup).is_err());
            if v == [0, 1, 25] {
                exercise_download(&root, &name, &signer);
            }
        }
    }

    // Serve just the two files attached to the GitHub release. Exercise
    // the same release parser, curl and signature checks as an installed app.
    fn serve(
        root: &Path,
        version: Version,
        requests: usize,
    ) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", server.server_addr());
        let tag = version_name(version);
        let setup = format!("ZigZag-{tag}-x86_64-windows-setup.exe");
        let sums = "SHA256SUMS-windows.txt";
        let asset = |name: &str| {
            serde_json::json!({
                "name": name,
                "size": fs::metadata(root.join(name)).unwrap().len(),
                "browser_download_url": format!("{origin}/{name}")
            })
        };
        let feed = serde_json::json!({
            "tag_name": format!("v{tag}"),
            "assets": [asset(&setup), asset(sums)],
        });
        let root = root.to_owned();
        let serving = std::thread::spawn(move || {
            let mut paths = vec![];
            for _ in 0..requests {
                let req = server
                    .recv_timeout(Duration::from_secs(240))
                    .unwrap()
                    .expect("updater request");
                let path = req.url().strip_prefix('/').unwrap().to_owned();
                if path == "latest" {
                    req.respond(tiny_http::Response::from_string(feed.to_string()))
                        .unwrap();
                } else {
                    assert!(path == setup || path == sums);
                    req.respond(tiny_http::Response::from_file(
                        fs::File::open(root.join(&path)).unwrap(),
                    ))
                    .unwrap();
                }
                paths.push(path);
            }
            paths
        });
        (format!("{origin}/latest"), serving)
    }

    fn exercise_download(root: &Path, name: &str, signer: &str) {
        let home = PathBuf::from(std::env::var_os("ZIGZAG_TEST_TRIAL").unwrap()).join("Downloads");
        let i = Install {
            scope: Scope::User,
            dir: home.clone(),
            home,
        };
        let (feed, serving) = serve(root, [0, 1, 25], 7);
        let release = fetch(&feed).unwrap();
        assert_eq!(release.version, [0, 1, 25]);
        let progress = std::cell::Cell::new(0);
        let stage = stage_release(&i, &release, signer, &|n| progress.set(n), &|| false).unwrap();
        assert_eq!(progress.get(), DOWNLOADED);
        assert_eq!(
            stage_release(&i, &release, signer, &|_| panic!("redownload"), &|| false).unwrap(),
            stage
        );
        assert_eq!(
            stage_release(&i, &release, signer, &|_| {}, &|| true).unwrap_err(),
            CANCELLED
        );
        let sum = fs::read_to_string(stage.join(READY)).unwrap();
        fs::write(stage.join(READY), "0".repeat(64)).unwrap();
        stage_release(&i, &release, signer, &|_| {}, &|| false).unwrap();
        assert_eq!(fs::read_to_string(stage.join(READY)).unwrap(), sum);
        let sums = "SHA256SUMS-windows.txt";
        assert_eq!(
            serving.join().unwrap(),
            ["latest", name, sums, sums, sums, name, sums]
        );
    }

    // Called only by the Windows release workflow on a disposable runner,
    // after Setup has installed the baseline in the runner's temp folder.
    #[test]
    #[ignore = "requires a registered, signed release on a disposable Windows runner"]
    fn release_upgrade() {
        assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
        let temp = PathBuf::from(std::env::var_os("RUNNER_TEMP").unwrap());
        let i = Scope::User
            .registered()
            .expect("registered current-user install");
        assert_eq!(
            i.dir.canonicalize().unwrap(),
            temp.join("ZigZag Test").canonicalize().unwrap()
        );
        let old = parse_version(&std::env::var("ZIGZAG_BASELINE").unwrap()).unwrap();
        let new = this_version();
        assert!(old <= new);
        assert!(!i.stage(new).exists(), "expected a clean staging directory");
        let id = trust::studio(&i.app(), old).expect("signed baseline");
        trust::installer(&i.dir.join(CACHE), old, &id, None).expect("valid recovery package");
        let (feed, serving) = serve(Path::new("dist"), new, 4);
        let drawing = temp.join("UpdateTrial.svg");
        fs::write(&drawing, r#"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="40mm" viewBox="0 0 40 40"><rect x="5" y="5" width="30" height="30" fill="red"/></svg>"#).unwrap();
        let mut studio = Command::new(i.app());
        studio
            .current_dir(&i.dir)
            .env("ZIGZAG_UPDATE_FEED", &feed)
            .arg("--no-mcp")
            .arg(drawing);
        let stage = i.stage(new);
        let job = Upgrade {
            install: &i,
            stage: &stage,
            old,
            new,
            profile: &id,
        };
        if old == new {
            // The first updater can't upgrade itself. Stage the real signed
            // assets, then require the installed editor to acknowledge startup.
            let release = fetch(&feed).unwrap();
            assert_eq!(
                stage_release(&i, &release, &id, &|_| {}, &|| false).unwrap(),
                stage
            );
            assert!(job.launch(studio, true));
        } else {
            // The previously published Studio discovers, downloads and
            // installs this version. Use its actual button and signed helper.
            let mut app = studio.spawn().unwrap();
            let invoked = Command::new("powershell.exe")
                .args(["-NoProfile", "-NonInteractive", "-Command"])
                .arg(include_str!("../../../packaging/windows/click-update.ps1"))
                .env("ZIGZAG_TEST_PID", app.id().to_string())
                .status()
                .unwrap();
            assert!(invoked.success());
            let until = Instant::now() + Duration::from_secs(120);
            while app.try_wait().unwrap().is_none() {
                assert!(Instant::now() < until, "the old editor did not quit");
                std::thread::sleep(Duration::from_millis(200));
            }
            assert!(app.wait().unwrap().success());
        }
        // The last request comes from the reopened editor after window
        // startup. A rollback reopens the old version and fails these checks.
        let paths = serving.join().unwrap();
        let name = format!("ZigZag-{}-x86_64-windows-setup.exe", version_name(new));
        assert_eq!(paths, ["latest", &name, "SHA256SUMS-windows.txt", "latest"]);
        assert!(stage.join(READY).is_file() && !stage.join(PENDING).exists());
        assert!(job.healthy(new));
        trust::installer(&i.dir.join(CACHE), new, &id, None).expect("signed next recovery package");
        fs::write(temp.join("zigzag-checked"), version_name(new)).unwrap();
    }

    #[test]
    #[ignore = "needs the isolated Inno Setup packages from test-update.ps1"]
    fn windows_installs_and_recovers() {
        let root = PathBuf::from(std::env::var_os("ZIGZAG_TEST_TRIAL").unwrap());
        let i = Install {
            scope: Scope::User,
            dir: root.join("Studio Test"),
            home: root.join("Updates"),
        };
        let old = [0, 1, 24];
        let new = [0, 1, 25];
        let stage = i.stage(new);
        fs::create_dir_all(&stage).unwrap();
        fs::create_dir(&i.dir).unwrap();
        fs::copy(root.join("trial24.exe"), stage.join(BACKUP)).unwrap();
        fs::copy(root.join("trial25.exe"), stage.join(SETUP)).unwrap();
        let id = trust::studio(
            &fixtures().join(r"v0.1.24\ZigZag-0.1.24-x86_64-windows\ZigZag.exe"),
            old,
        )
        .unwrap();
        let job = Upgrade {
            install: &i,
            stage: &stage,
            old,
            new,
            profile: &id,
        };
        let _guard = trust::lock(&stage.join(SETUP)).unwrap();
        let _backup = trust::lock(&stage.join(BACKUP)).unwrap();
        assert!(job.install(BACKUP) && job.healthy(old));
        assert_eq!(
            fs::read(i.dir.join(CACHE)).unwrap(),
            fs::read(stage.join(BACKUP)).unwrap()
        );
        let mut parent = Command::new(i.app()).arg(SELF_CHECK).spawn().unwrap();
        let mut ack = vec![];
        assert_eq!(wait_for_exit(parent.id(), &mut ack), Left::Clean);
        assert!(parent.wait().unwrap().success());
        assert_eq!(ack, b"1\n");
        // A self-check exits without drawing a window. Use it to exercise
        // the real startup monitor and the full recovery install.
        let calls = std::cell::RefCell::new(Vec::new());
        assert!(job.run(|watch| {
            calls.borrow_mut().push(watch);
            if !watch {
                return true;
            }
            let mut cmd = Command::new(i.app());
            cmd.arg(SELF_CHECK);
            job.launch(cmd, true)
        }));
        assert_eq!(*calls.borrow(), [true, false]);
        assert_eq!(noted(&i.state(), PUT_BACK), Some(new));
        assert!(job.healthy(old));
        assert!(job.run(|watch| watch));
        assert!(job.healthy(new));
        assert_eq!(
            fs::read(i.dir.join(CACHE)).unwrap(),
            fs::read(stage.join(SETUP)).unwrap()
        );
    }
}
