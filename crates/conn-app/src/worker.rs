//! The background thread: reads the PC, applies limits and feeds the guard.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use conn_core::{App, Limits, Reading};
use futures::channel::mpsc::UnboundedSender;
use gpui::RenderImage;

pub enum Command {
    Want {
        wanted: BTreeMap<String, Limits>,
        chosen: Vec<String>,
    },
    AllOff,
    Heartbeat,
    End(Vec<u32>),
    /// The hang guard already put things back.
    Released(String),
}

pub enum Event {
    Sample {
        reading: Reading,
        apps: Vec<App>,
    },
    Icons(HashMap<String, Arc<RenderImage>>),
    /// What Windows refused, in words.
    Refused(Vec<String>),
    /// Limits are gone and the window should show neutral again.
    Cleared(String),
    Notice(String),
    Gpu(Option<String>),
}

pub fn start(demo: bool, events: UnboundedSender<Event>) -> Sender<Command> {
    let (commands, inbox) = std::sync::mpsc::channel();
    let again = commands.clone();
    std::thread::spawn(move || {
        if demo {
            run_demo(&inbox, &events);
        } else {
            #[cfg(windows)]
            run_real(&inbox, &events, &again);
        }
        drop(again);
    });
    commands
}

/// Wait for the next command, or return `None` when the next reading is due.
/// `Err` means the window is gone.
fn next(inbox: &Receiver<Command>, due: Instant) -> Result<Option<Command>, ()> {
    match inbox.recv_timeout(due.saturating_duration_since(Instant::now())) {
        Ok(c) => Ok(Some(c)),
        Err(RecvTimeoutError::Timeout) => Ok(None),
        Err(RecvTimeoutError::Disconnected) => Err(()),
    }
}

fn run_demo(inbox: &Receiver<Command>, events: &UnboundedSender<Event>) {
    let _ = events.unbounded_send(Event::Gpu(Some("GeForce GTX 1080 Ti".to_owned())));
    // A full minute of past readings, so the graphs start filled.
    for tick in 0..60 {
        let (reading, apps) = crate::demo::sample(tick);
        let _ = events.unbounded_send(Event::Sample { reading, apps });
    }
    let mut tick = 60;
    let mut due = Instant::now() + Duration::from_secs(1);
    loop {
        match next(inbox, due) {
            Err(()) => return,
            Ok(Some(_)) => {}
            Ok(None) => {
                due += Duration::from_secs(1);
                let (reading, apps) = crate::demo::sample(tick);
                tick += 1;
                if events
                    .unbounded_send(Event::Sample { reading, apps })
                    .is_err()
                {
                    return;
                }
            }
        }
    }
}

#[cfg(windows)]
fn run_real(inbox: &Receiver<Command>, events: &UnboundedSender<Event>, again: &Sender<Command>) {
    use std::collections::HashSet;

    use conn_core::Sampler;
    use conn_core::journal::Journal;
    use conn_core::win::{engine, icon};

    let send = |e| events.unbounded_send(e).is_ok();
    let journal = Journal::default_location();

    // Something was left changed, so the last run did not end cleanly.
    if let Ok(left) = Journal::load(&journal)
        && !left.is_empty()
    {
        let failed = engine::restore_from(&left, &HashMap::new());
        let _ = Journal::default().save(&journal);
        send(Event::Notice(
            "Conn put back changes left over from last time.".to_owned(),
        ));
        send(Event::Refused(failed));
    }

    let mut guard = crate::guard::Link::start(&journal, again.clone());
    if guard.is_none() {
        send(Event::Notice(
            "The hang guard did not start. Controls still work.".to_owned(),
        ));
    }

    let mut sampler = Sampler::new();
    send(Event::Gpu(sampler.gpu_name()));
    let mut engine = engine::Engine::new(journal);
    let mut wanted = BTreeMap::new();
    let mut chosen = Vec::new();
    let mut apps: Vec<App> = Vec::new();
    let mut seen_icons: HashSet<String> = HashSet::new();
    let mut due = Instant::now();
    loop {
        match next(inbox, due) {
            Err(()) => break,
            Ok(Some(Command::Want {
                wanted: w,
                chosen: c,
            })) => {
                wanted = w;
                chosen = c;
                send(Event::Refused(engine.sync(&apps, &wanted, &chosen)));
            }
            Ok(Some(Command::AllOff)) => {
                wanted.clear();
                chosen.clear();
                send(Event::Refused(engine.release_all()));
            }
            Ok(Some(Command::Heartbeat)) => {
                if let Some(g) = &mut guard {
                    g.beat();
                }
            }
            Ok(Some(Command::End(pids))) => {
                let failed = pids
                    .into_iter()
                    .filter_map(|pid| engine::end(pid).err())
                    .collect();
                send(Event::Refused(failed));
            }
            Ok(Some(Command::Released(why))) => {
                wanted.clear();
                chosen.clear();
                engine.forget();
                send(Event::Cleared(why));
            }
            Ok(None) => {
                due = Instant::now() + Duration::from_secs(1);
                let (reading, fresh) = sampler.sample();
                apps = fresh;
                // New processes of a limited app get the limits too.
                if !wanted.is_empty() {
                    send(Event::Refused(engine.sync(&apps, &wanted, &chosen)));
                }
                let mut icons = HashMap::new();
                for app in &apps {
                    if let Some(exe) = &app.exe
                        && seen_icons.insert(app.key.clone())
                        && let Some(found) = icon::of(exe)
                        && let Some(image) =
                            image::RgbaImage::from_raw(found.width, found.height, found.bgra)
                    {
                        let frame = image::Frame::new(image);
                        icons.insert(app.key.clone(), Arc::new(RenderImage::new(vec![frame])));
                    }
                }
                if !icons.is_empty() {
                    send(Event::Icons(icons));
                }
                if !send(Event::Sample {
                    reading,
                    apps: apps.clone(),
                }) {
                    break;
                }
            }
        }
    }
    engine.release_all();
}
