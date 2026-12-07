//! "Add notchbase to your AIs": runs the installer on a worker thread and keeps what Settings shows of it.
//!
//! Looking at the AI clients and writing their settings touches files, and Claude Code's goes through its own command,
//! so none of it runs on the UI thread. One job runs at a time. When it finishes it looks at every client again, posts
//! what it found and wakes the app, which takes it the next frame. Nothing here polls, and nothing runs until Settings
//! asks: when Settings › Assistant opens, and when a button is pressed.

use std::panic::{self, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::Arc;

use crate::assistant::connect::{self, ClientStatus, Env, Outcome};
use crate::bridge::{Connect, ConnectView, Report};
use crate::poll::{Mailbox, Wake};

const NO_THREAD: &str = "Couldn't start. Try again in a moment.";
const WENT_WRONG: &str = "Something went wrong while looking at your AIs, so nothing more was changed.";

/// What the installer can do. The real one reads this computer; tests give it a folder of their own.
pub(in crate::app) trait Engine: Send + Sync {
    fn scan(&self) -> Result<Vec<ClientStatus>, String>;
    fn add_all(&self) -> Result<Vec<Outcome>, String>;
    fn remove_all(&self) -> Result<Vec<Outcome>, String>;
    fn add_one(&self, id: &str) -> Result<Outcome, String>;
    fn remove_one(&self, id: &str) -> Result<Outcome, String>;
}

/// The installer pointed at one machine, with notchbase's own executable as the program the clients will run.
pub(in crate::app) struct Machine {
    place: Place,
}

enum Place {
    /// This computer, read when a job runs and never before.
    Here,
    /// A machine laid out under a folder. Only tests use one.
    #[cfg_attr(not(test), allow(dead_code, reason = "tests point the installer at a folder of their own"))]
    Given(Env, PathBuf),
}

impl Machine {
    pub(in crate::app) fn here() -> Self {
        Self { place: Place::Here }
    }

    #[cfg(test)]
    fn given(env: Env, exe: PathBuf) -> Self {
        Self { place: Place::Given(env, exe) }
    }

    fn look(&self) -> Result<(Env, PathBuf), String> {
        match &self.place {
            Place::Given(env, exe) => Ok((env.clone(), exe.clone())),
            Place::Here => {
                // A test that reached this would read, and could write, the real home folder.
                if cfg!(test) {
                    panic!("a test must give the installer a home folder of its own");
                }
                Ok((Env::current()?, connect::own_exe()?))
            }
        }
    }
}

impl Engine for Machine {
    fn scan(&self) -> Result<Vec<ClientStatus>, String> {
        let (env, exe) = self.look()?;
        Ok(connect::scan(&env, &exe))
    }

    fn add_all(&self) -> Result<Vec<Outcome>, String> {
        let (env, exe) = self.look()?;
        connect::add_all(&env, &exe)
    }

    fn remove_all(&self) -> Result<Vec<Outcome>, String> {
        let (env, exe) = self.look()?;
        connect::remove_all(&env, &exe)
    }

    fn add_one(&self, id: &str) -> Result<Outcome, String> {
        let (env, exe) = self.look()?;
        connect::add_one(&env, id, &exe)
    }

    fn remove_one(&self, id: &str) -> Result<Outcome, String> {
        let (env, exe) = self.look()?;
        connect::remove_one(&env, id, &exe)
    }
}

/// What a job found, posted from its thread.
struct Finished {
    job: Connect,
    /// What the add or remove did, or why it couldn't start. None for a scan.
    outcomes: Option<Result<Vec<Outcome>, String>>,
    /// Where every client stands after it.
    clients: Result<Vec<ClientStatus>, String>,
}

pub(in crate::app) struct Connector {
    engine: Arc<dyn Engine>,
    mail: Mailbox<Finished>,
    view: ConnectView,
    serial: u64,
}

impl Connector {
    pub(in crate::app) fn start(wake: &Wake) -> Self {
        Self::with(Arc::new(Machine::here()), wake)
    }

    fn with(engine: Arc<dyn Engine>, wake: &Wake) -> Self {
        Self { engine, mail: Mailbox::new(Arc::clone(wake)), view: ConnectView::default(), serial: 0 }
    }

    pub(in crate::app) fn view(&self) -> &ConnectView {
        &self.view
    }

    /// Starts the job on a worker thread, and says whether it did. While one runs another is turned down: it ends
    /// with a scan anyway, and the buttons are disabled meanwhile.
    pub(in crate::app) fn request(&mut self, job: Connect) -> bool {
        if self.view.busy.is_some() {
            return false;
        }
        self.view.busy = Some(job);
        let (engine, mail) = (Arc::clone(&self.engine), self.mail.clone());
        let work = move || {
            let done = panic::catch_unwind(AssertUnwindSafe(|| run(&*engine, job))).unwrap_or_else(|_| Finished {
                job,
                outcomes: Some(Err(WENT_WRONG.to_owned())),
                clients: Err(WENT_WRONG.to_owned()),
            });
            mail.post(done);
        };
        if std::thread::Builder::new().name("notchbase-connect".into()).spawn(work).is_err() {
            self.view.busy = None;
            self.finish(Finished {
                job,
                outcomes: Some(Err(NO_THREAD.to_owned())),
                clients: Err(NO_THREAD.to_owned()),
            });
        }
        true
    }

    /// Takes what finished jobs posted, and says whether there was any.
    pub(in crate::app) fn take(&mut self) -> bool {
        let done = self.mail.take();
        let any = !done.is_empty();
        for done in done {
            self.view.busy = None;
            self.finish(done);
        }
        any
    }

    fn finish(&mut self, done: Finished) {
        let Finished { job, outcomes, clients } = done;
        self.view.scanned = true;
        let scan_failed = clients.as_ref().err().cloned();
        if let Ok(clients) = clients {
            self.view.clients = clients;
        }
        // A look at the clients starts a fresh visit, so what an earlier run said goes. A run's report outlives the
        // look that follows it.
        self.view.report = match outcomes {
            Some(outcomes) => {
                self.serial += 1;
                let (failed, outcomes) = match outcomes {
                    Ok(outcomes) => (scan_failed, outcomes),
                    Err(why) => (Some(why), Vec::new()),
                };
                Some(Report { serial: self.serial, run: job, failed, outcomes })
            }
            None => scan_failed.map(|why| {
                self.serial += 1;
                Report { serial: self.serial, run: job, failed: Some(why), outcomes: Vec::new() }
            }),
        };
    }
}

/// The job, then a look at where every client stands now.
fn run(engine: &dyn Engine, job: Connect) -> Finished {
    let outcomes = match job {
        Connect::Scan => None,
        Connect::AddAll => Some(engine.add_all()),
        Connect::RemoveAll => Some(engine.remove_all()),
        Connect::Add(id) => Some(engine.add_one(id).map(|outcome| vec![outcome])),
        Connect::Remove(id) => Some(engine.remove_one(id).map(|outcome| vec![outcome])),
    };
    Finished { job, outcomes, clients: engine.scan() }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::sync::{Mutex, MutexGuard};
    use std::thread::{self, ThreadId};
    use std::time::Duration;

    use crate::assistant::connect::{Change, Platform, State};

    use super::*;

    const EXE: &str = "/Applications/notchbase.app/Contents/MacOS/notchbase";
    const WAIT: Duration = Duration::from_secs(10);

    /// A home folder under the system's temporary one, with the folders that make two clients look installed.
    struct Home(PathBuf);

    impl Home {
        fn new() -> Self {
            static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!("notchbase-connector-test-{}-{n}", std::process::id()));
            std::fs::create_dir_all(path.join(".cursor")).unwrap();
            std::fs::create_dir_all(path.join(".codex")).unwrap();
            Self(path)
        }

        fn env(&self) -> Env {
            Env::in_home(Platform::Mac, &self.0)
        }

        fn cursor(&self) -> PathBuf {
            self.0.join(".cursor").join("mcp.json")
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Wakes a channel, so a test can wait for the worker instead of guessing how long it takes.
    fn woken() -> (Wake, Receiver<()>) {
        let (send, receive) = channel();
        let send = Mutex::new(send);
        let wake: Wake = Arc::new(move || {
            let _ = send.lock().unwrap().send(());
        });
        (wake, receive)
    }

    fn finish(connector: &mut Connector, woke: &Receiver<()>) {
        woke.recv_timeout(WAIT).expect("the worker finished");
        assert!(connector.take());
    }

    fn on_a_temp_home(home: &Home, exe: &str) -> (Connector, Receiver<()>) {
        let (wake, woke) = woken();
        let machine = Machine::given(home.env(), PathBuf::from(exe));
        (Connector::with(Arc::new(machine), &wake), woke)
    }

    fn state<'a>(connector: &'a Connector, id: &str) -> &'a State {
        &connector.view().clients.iter().find(|client| client.id == id).expect("the client is listed").state
    }

    #[test]
    fn nothing_runs_until_asked() {
        let home = Home::new();
        let (connector, woke) = on_a_temp_home(&home, EXE);
        assert!(!connector.view().scanned && connector.view().busy.is_none() && connector.view().clients.is_empty());
        assert!(woke.try_recv().is_err());
        assert!(!home.cursor().exists());
    }

    #[test]
    fn scan_reads_the_machine_and_changes_nothing() {
        let home = Home::new();
        let (mut connector, woke) = on_a_temp_home(&home, EXE);
        assert!(connector.request(Connect::Scan));
        finish(&mut connector, &woke);
        assert!(connector.view().scanned && connector.view().busy.is_none() && connector.view().report.is_none());
        assert_eq!(state(&connector, "cursor"), &State::NotAdded);
        assert_eq!(state(&connector, "codex"), &State::NotAdded);
        assert_eq!(state(&connector, "zed"), &State::NotInstalled);
        assert!(!home.cursor().exists(), "a look writes nothing");
    }

    #[test]
    fn add_all_writes_the_own_exe_and_remove_all_takes_it_out() {
        let home = Home::new();
        let (mut connector, woke) = on_a_temp_home(&home, EXE);
        connector.request(Connect::AddAll);
        finish(&mut connector, &woke);
        let written = std::fs::read_to_string(home.cursor()).unwrap();
        assert!(written.contains(EXE) && written.contains("mcpServers"), "{written}");
        assert_eq!(state(&connector, "cursor"), &State::Added, "the run ends with a look");
        let report = connector.view().report.as_ref().expect("a report");
        assert_eq!((report.run, report.failed.as_deref()), (Connect::AddAll, None));
        let cursor = connector.view().outcome("cursor").expect("cursor is in it");
        assert_eq!(cursor.result, Ok(Change::Added));
        assert_eq!(
            connector.view().outcome("zed").map(|outcome| outcome.result.clone()),
            Some(Ok(Change::NotInstalled))
        );

        connector.request(Connect::RemoveAll);
        finish(&mut connector, &woke);
        assert_eq!(state(&connector, "cursor"), &State::NotAdded);
        assert!(!std::fs::read_to_string(home.cursor()).unwrap_or_default().contains(EXE));
        assert_eq!(connector.view().report.as_ref().map(|report| report.run), Some(Connect::RemoveAll));
    }

    #[test]
    fn one_client_alone_is_added_and_removed() {
        let home = Home::new();
        let (mut connector, woke) = on_a_temp_home(&home, EXE);
        connector.request(Connect::Add("cursor"));
        finish(&mut connector, &woke);
        assert_eq!(state(&connector, "cursor"), &State::Added);
        assert_eq!(state(&connector, "codex"), &State::NotAdded, "the others are as they were");
        assert_eq!(connector.view().report.as_ref().map(|report| report.outcomes.len()), Some(1));
        connector.request(Connect::Remove("cursor"));
        finish(&mut connector, &woke);
        assert_eq!(state(&connector, "cursor"), &State::NotAdded);
    }

    #[test]
    fn a_new_look_clears_what_the_last_run_said_but_the_rescan_after_a_run_does_not() {
        let home = Home::new();
        let (mut connector, woke) = on_a_temp_home(&home, EXE);
        connector.request(Connect::AddAll);
        finish(&mut connector, &woke);
        let first = connector.view().report.as_ref().map(|report| report.serial);
        assert!(first.is_some(), "the report survives the rescan that ended its own run");
        connector.request(Connect::Scan);
        finish(&mut connector, &woke);
        assert!(connector.view().report.is_none(), "coming back to Settings starts clean");
        connector.request(Connect::RemoveAll);
        finish(&mut connector, &woke);
        assert!(connector.view().report.as_ref().is_some_and(|report| Some(report.serial) > first));
    }

    #[test]
    fn a_path_that_is_not_full_is_refused_in_words() {
        let home = Home::new();
        let (mut connector, woke) = on_a_temp_home(&home, "notchbase");
        connector.request(Connect::AddAll);
        finish(&mut connector, &woke);
        let report = connector.view().report.as_ref().expect("a report");
        assert_eq!(report.failed.as_deref(), Some("notchbase's location isn't a full path."));
        assert!(report.outcomes.is_empty());
        assert!(connector.view().scanned, "the clients are still listed");
        assert!(!home.cursor().exists());
    }

    #[test]
    fn a_second_request_while_one_runs_is_turned_down() {
        let (wake, woke) = woken();
        let (engine, gate) = Blocking::new();
        let mut connector = Connector::with(Arc::new(engine), &wake);
        assert!(connector.request(Connect::AddAll));
        assert!(!connector.request(Connect::RemoveAll), "one at a time");
        assert_eq!(connector.view().busy, Some(Connect::AddAll));
        gate.send(()).unwrap();
        finish(&mut connector, &woke);
        assert_eq!(connector.view().busy, None);
        assert!(connector.request(Connect::Scan), "free again");
    }

    #[test]
    fn the_work_is_not_done_on_the_calling_thread() {
        let (wake, woke) = woken();
        let (engine, gate) = Blocking::new();
        let seen = Arc::clone(&engine.threads);
        let mut connector = Connector::with(Arc::new(engine), &wake);
        // The engine blocks until the test lets it go, so if this call ran it here it would never return.
        assert!(connector.request(Connect::AddAll));
        assert!(!connector.take(), "nothing finished while the engine waits");
        assert_eq!(connector.view().busy, Some(Connect::AddAll));
        gate.send(()).unwrap();
        finish(&mut connector, &woke);
        let threads = seen.lock().unwrap();
        assert!(!threads.is_empty() && threads.iter().all(|id| *id != thread::current().id()), "{threads:?}");
    }

    #[test]
    fn a_worker_that_panics_does_not_leave_the_row_spinning() {
        let (wake, woke) = woken();
        let mut connector = Connector::with(Arc::new(Panicking), &wake);
        connector.request(Connect::AddAll);
        finish(&mut connector, &woke);
        assert_eq!(connector.view().busy, None);
        assert_eq!(connector.view().report.as_ref().and_then(|report| report.failed.as_deref()), Some(WENT_WRONG));
    }

    /// An engine that waits for the test at the start of every call and notes which thread it ran on.
    struct Blocking {
        gate: Mutex<Receiver<()>>,
        threads: Arc<Mutex<Vec<ThreadId>>>,
    }

    impl Blocking {
        fn new() -> (Self, Sender<()>) {
            let (send, receive) = channel();
            (Self { gate: Mutex::new(receive), threads: Arc::default() }, send)
        }

        fn enter(&self) {
            self.threads.lock().unwrap().push(thread::current().id());
            let gate: MutexGuard<'_, Receiver<()>> = self.gate.lock().unwrap();
            // Let go by the test, or by it ending: either way a thread left waiting forever is the worse outcome.
            let _ = gate.recv_timeout(WAIT);
        }
    }

    impl Engine for Blocking {
        fn scan(&self) -> Result<Vec<ClientStatus>, String> {
            self.threads.lock().unwrap().push(thread::current().id());
            Ok(Vec::new())
        }
        fn add_all(&self) -> Result<Vec<Outcome>, String> {
            self.enter();
            Ok(Vec::new())
        }
        fn remove_all(&self) -> Result<Vec<Outcome>, String> {
            self.enter();
            Ok(Vec::new())
        }
        fn add_one(&self, _: &str) -> Result<Outcome, String> {
            Err("not here".into())
        }
        fn remove_one(&self, _: &str) -> Result<Outcome, String> {
            Err("not here".into())
        }
    }

    struct Panicking;

    impl Engine for Panicking {
        fn scan(&self) -> Result<Vec<ClientStatus>, String> {
            Ok(Vec::new())
        }
        fn add_all(&self) -> Result<Vec<Outcome>, String> {
            panic!("the engine broke")
        }
        fn remove_all(&self) -> Result<Vec<Outcome>, String> {
            Ok(Vec::new())
        }
        fn add_one(&self, _: &str) -> Result<Outcome, String> {
            Err(String::new())
        }
        fn remove_one(&self, _: &str) -> Result<Outcome, String> {
            Err(String::new())
        }
    }

    #[test]
    fn the_real_machine_is_never_reached_from_a_test() {
        let caught = panic::catch_unwind(|| Machine::here().scan());
        assert!(caught.is_err(), "a test that forgot to give the installer a home would have read the real one");
    }
}
