// SPDX-License-Identifier: Apache-2.0
// Copyright (c) 2026 Alesson Queiroz and the Caecilia contributors.

//! What the console shows, read once a frame: the parameters, the
//! controller's history, the audio thread's telemetry. Every part draws
//! from the same reading, so they never disagree.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use caecilia_model::{DivisionKind, Organ, StopId};
use caecilia_registration::{FACTORY_GENERALS, Reason, RegistrationEngine, RegistrationState};

use super::Shared;
use super::demos::{self, Script, Tour, tour_row};
use super::library::{Entry, organs_folder, scan};
use super::look::{DAY, Look, NIGHT};
use super::sound::{self as sound_page, LearnView, SoundView};
use crate::console::GENERALS;
use crate::params::{KEY_NAMES, TEMPERAMENT_NAMES};
use crate::telemetry::TELEMETRY_CHESTS;

/// Readings of a chest's wind kept for its trace: two seconds of frames.
const TRACE: usize = 120;

/// Pascals in a millimetre of water.
const PA_PER_MM: f32 = 9.806_65;

/// A run of drawstops under one plate.
pub(crate) struct Section {
    /// The division's name as it's written, and as the plate engraves it.
    pub(crate) name: String,
    pub(crate) title: String,
    pub(crate) note: String,
    pub(crate) stops: Vec<usize>,
}

/// The two models the sustain pedal alternates, by name.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct PedalView {
    pub(crate) first: String,
    pub(crate) second: String,
    /// Which of the two is drawn, 0 or 1, if either.
    pub(crate) on: Option<u8>,
}

/// A keyboard: a manual or the pedalboard.
pub(crate) struct Keyboard {
    /// The division's name, as the keyboard is announced.
    pub(crate) name: String,
    pub(crate) title: String,
    pub(crate) note: String,
    /// 0-based MIDI channel, if it has one.
    pub(crate) channel: Option<usize>,
    pub(crate) low: u8,
    pub(crate) high: u8,
    /// The couplers that bring another division to it.
    pub(crate) coupled_by: Vec<usize>,
}

/// Where everything of an organ goes on the console, worked out once.
pub(crate) struct Layout {
    /// The bottom manual's division and the pedal's, on the left jamb.
    pub(crate) left: Vec<Section>,
    /// The other manuals', on the right.
    pub(crate) right: Vec<Section>,
    /// The manuals, top first.
    pub(crate) manuals: Vec<Keyboard>,
    pub(crate) pedal: Option<Keyboard>,
    /// Whether a chest has a tremulant.
    pub(crate) tremulant: bool,
    /// What the swell shoe closes.
    pub(crate) swell: String,
}

fn roman(n: usize) -> &'static str {
    ["I", "II", "III", "IV", "V", "VI"]
        .get(n)
        .copied()
        .unwrap_or("")
}

fn channel_note(channel: i32) -> String {
    if channel >= 0 {
        format!("ch {}", channel + 1)
    } else {
        String::new()
    }
}

impl Layout {
    pub(crate) fn of(organ: &Organ) -> Layout {
        let mut manuals: Vec<_> = organ
            .manuals()
            .iter()
            .filter(|m| {
                organ
                    .division(m.division)
                    .is_some_and(|d| d.kind == DivisionKind::Manual)
            })
            .collect();
        manuals.sort_by_key(|m| m.index);
        let pedal = organ.manuals().iter().find(|m| {
            organ
                .division(m.division)
                .is_some_and(|d| d.kind == DivisionKind::Pedal)
        });
        let section = |division, numeral: Option<usize>, channel: i32| {
            let d = organ.division(division);
            let name = d.map_or("", |d| d.name.as_str());
            let channel = channel_note(channel);
            let note = match numeral {
                Some(n) if channel.is_empty() => roman(n).to_string(),
                Some(n) => format!("{}  \u{b7}  {channel}", roman(n)),
                None => channel,
            };
            Section {
                name: name.to_string(),
                title: name.to_uppercase(),
                note,
                stops: organ
                    .stops()
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| s.division == division)
                    .map(|(n, _)| n)
                    .collect(),
            }
        };
        let mut left = Vec::new();
        let mut right = Vec::new();
        for (i, m) in manuals.iter().enumerate() {
            let s = section(m.division, Some(i), m.midi_channel);
            if i == 0 { left.push(s) } else { right.push(s) }
        }
        if let Some(p) = pedal {
            left.push(section(p.division, None, p.midi_channel));
        }
        let keyboard = |m: &caecilia_model::Manual, title: String| Keyboard {
            name: organ
                .division(m.division)
                .map_or_else(String::new, |d| d.name.clone()),
            title,
            note: channel_note(m.midi_channel),
            channel: usize::try_from(m.midi_channel).ok(),
            low: m.low_note,
            high: m.high_note,
            coupled_by: organ
                .couplers()
                .iter()
                .enumerate()
                .filter(|(_, c)| c.to == m.division)
                .map(|(n, _)| n)
                .collect(),
        };
        let division_name = |m: &caecilia_model::Manual| {
            organ
                .division(m.division)
                .map_or_else(String::new, |d| d.name.to_uppercase())
        };
        let mut keyboards: Vec<Keyboard> = manuals
            .iter()
            .enumerate()
            .map(|(i, m)| keyboard(m, format!("{}  {}", roman(i), division_name(m))))
            .collect();
        keyboards.reverse();
        let swell: Vec<&str> = organ
            .divisions()
            .iter()
            .filter(|d| d.enclosed)
            .map(|d| d.name.as_str())
            .collect();
        Layout {
            left,
            right,
            manuals: keyboards,
            pedal: pedal.map(|p| keyboard(p, division_name(p))),
            tremulant: organ.windchests().iter().any(|c| c.has_tremulant),
            swell: if swell.is_empty() {
                "Swell".into()
            } else {
                swell.join(", ")
            },
        }
    }
}

/// A chest's wind as its gauge shows it.
#[derive(Clone, PartialEq)]
pub(crate) struct ChestReading {
    pub(crate) name: String,
    pub(crate) nominal_mm: f32,
    pub(crate) now_mm: f32,
    pub(crate) trace: Vec<f32>,
    pub(crate) note: String,
}

/// A step of the history: how it reads, and how far it is from where the
/// registration is (0 here, below 0 behind, above 0 ahead on the branch
/// redo follows).
#[derive(Clone, PartialEq, Hash)]
pub(crate) struct Step {
    pub(crate) label: String,
    pub(crate) distance: i32,
}

/// Why a stop is, or is not, drawn: the stop, and the rest of the sentence.
#[derive(Clone, PartialEq, Hash)]
pub(crate) struct Why {
    pub(crate) drawn: bool,
    pub(crate) lead: String,
    pub(crate) rest: String,
}

/// The registration panel's text: its summary, the last steps (true where
/// the registration is), and why.
type RegistrationText = (String, Vec<Step>, Vec<Why>);

/// The organ library as the wind panel shows it while it is open: each
/// organ's name and whether it is the one playing, what went wrong
/// loading one, and where organs are found.
#[derive(Clone, PartialEq, Hash)]
pub(crate) struct LibraryView {
    pub(crate) entries: Vec<(String, bool)>,
    pub(crate) message: Option<Foot>,
    pub(crate) folder: String,
}

/// What the library's foot line says in place of where organs are found:
/// what went wrong (in red), or what to do instead.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Foot {
    Error(String),
    Note(String),
}

impl Foot {
    pub(crate) fn text(&self) -> &str {
        match self {
            Foot::Error(text) | Foot::Note(text) => text,
        }
    }
}

/// The demonstrations as the wind panel shows them while they are open:
/// the row playing, and the stop the tour is on.
#[derive(Clone, PartialEq, Hash)]
pub(crate) struct DemosView {
    /// The page of the list showing.
    pub(crate) page: usize,
    pub(crate) playing: Option<usize>,
    pub(crate) tour: Option<String>,
}

/// What the registration models show.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct ModelsView {
    /// The page of the list showing.
    pub(crate) page: usize,
    /// The models this organ has, by their number.
    pub(crate) numbers: Vec<usize>,
    /// Each one's name, and the key that chooses it.
    pub(crate) rows: Vec<(String, Option<String>)>,
    /// The row whose stops are what's drawn, if one is.
    pub(crate) current: Option<usize>,
    /// Whether a press binds a key rather than drawing the model.
    pub(crate) assigning: bool,
    /// The model waiting for its key.
    pub(crate) waiting: Option<String>,
    /// The models the sustain pedal alternates.
    pub(crate) pedal: (Option<usize>, Option<usize>),
    /// Whether a press chooses a model for the sustain pedal.
    pub(crate) choosing_pedal: bool,
}

/// Remember that `mask` is the registration `name` drew, the last few only.
pub(crate) fn name_registration(named: &RefCell<Vec<(u64, String)>>, mask: u64, name: &str) {
    let mut named = named.borrow_mut();
    named.retain(|(m, _)| *m != mask);
    named.push((mask, name.to_string()));
    if named.len() > 64 {
        named.remove(0);
    }
}

/// One frame's reading.
pub(crate) struct Snapshot {
    pub(crate) look: Look,
    pub(crate) organ: Arc<Organ>,
    pub(crate) layout: Rc<Layout>,
    pub(crate) drawn: Vec<bool>,
    pub(crate) couplers: Vec<bool>,
    pub(crate) tremulant: bool,
    /// The general last recalled.
    pub(crate) general: Option<usize>,
    /// Which generals hold something.
    pub(crate) generals_set: [bool; GENERALS],
    /// Set is pressed: the next general piston stores what is drawn.
    pub(crate) set_armed: bool,
    pub(crate) swell: f32,
    /// Keys held, by MIDI channel.
    pub(crate) held: [u128; 16],
    pub(crate) chests: Vec<ChestReading>,
    pub(crate) summary: String,
    /// The way from the opening to here, the last few steps; true marks
    /// where the registration is.
    pub(crate) history: Vec<Step>,
    pub(crate) why: Vec<Why>,
    pub(crate) tuning: String,
    pub(crate) wind_steady: bool,
    pub(crate) cpu: String,
    /// What a keyboard switched to another manual now plays.
    pub(crate) route: Option<String>,
    /// The models the sustain pedal alternates, once both are chosen.
    pub(crate) pedal: Option<PedalView>,
    /// The organ library, while it is open.
    pub(crate) library: Option<LibraryView>,
    /// The demonstrations, while they are open.
    pub(crate) demos: Option<DemosView>,
    pub(crate) models: Option<ModelsView>,
    /// The sound panel, while it is open.
    pub(crate) sound: Option<SoundView>,
}

pub(crate) fn hash_of(f: impl FnOnce(&mut DefaultHasher)) -> u64 {
    let mut h = DefaultHasher::new();
    f(&mut h);
    h.finish()
}

impl Snapshot {
    /// What the jambs show.
    pub(crate) fn stops_key(&self) -> u64 {
        hash_of(|h| (&self.drawn, &self.couplers, self.tremulant).hash(h))
    }

    /// What the shoes show.
    pub(crate) fn shoes_key(&self) -> u64 {
        hash_of(|h| ((self.swell * 100.0).round() as i32, self.general).hash(h))
    }

    /// What the pedalboard shows.
    pub(crate) fn pedal_key(&self) -> u64 {
        let channel = self.layout.pedal.as_ref().and_then(|p| p.channel);
        hash_of(|h| {
            (channel.map(|c| self.held[c]), self.general).hash(h);
        })
    }

    /// What the registration panel shows.
    pub(crate) fn registration_key(&self) -> u64 {
        hash_of(|h| (&self.summary, &self.history, &self.why).hash(h))
    }

    /// What the wind panel shows.
    pub(crate) fn wind_key(&self) -> u64 {
        hash_of(|h| {
            self.library.hash(h);
            self.demos.hash(h);
            self.models.hash(h);
            self.sound.hash(h);
            for c in &self.chests {
                c.now_mm.to_bits().hash(h);
                c.note.hash(h);
                for v in &c.trace {
                    v.to_bits().hash(h);
                }
            }
        })
    }

    /// What the status chips show.
    pub(crate) fn status_key(&self) -> u64 {
        hash_of(|h| (&self.tuning, self.wind_steady, &self.cpu).hash(h))
    }
}

/// The stops drawn on a run of sections, and the couplers drawn.
pub(crate) fn describe_stops(snapshot: &Snapshot, sections: &[Section], couplers: bool) -> String {
    let organ = &snapshot.organ;
    let mut drawn: Vec<String> = sections
        .iter()
        .flat_map(|s| s.stops.iter())
        .filter(|&&n| snapshot.drawn.get(n).copied().unwrap_or(false))
        .filter_map(|&n| organ.stops().get(n).map(|s| s.name.clone()))
        .collect();
    if couplers {
        drawn.extend(
            organ
                .couplers()
                .iter()
                .zip(&snapshot.couplers)
                .filter(|(_, on)| **on)
                .map(|(c, _)| c.name.clone()),
        );
        if snapshot.tremulant && snapshot.layout.tremulant {
            drawn.push("Tremulant".into());
        }
    }
    if drawn.is_empty() {
        "nothing drawn".into()
    } else {
        format!("{} drawn", drawn.join(", "))
    }
}

/// A key's name: C4 for 60.
pub(crate) fn note_name(note: u8) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B",
    ];
    format!(
        "{}{}",
        NAMES[usize::from(note % 12)],
        i32::from(note / 12) - 1
    )
}

/// A stop's name without its pitch: "Basson-Hautbois" of "Basson-Hautbois 8".
pub(crate) fn bare_name(name: &str) -> &str {
    let words: Vec<&str> = name.split_whitespace().collect();
    let is_pitch = |w: &str| {
        w.chars().all(|c| c.is_ascii_digit() || c == '/')
            || w.chars().all(|c| matches!(c, 'I' | 'V' | 'X'))
    };
    match words.iter().rposition(|w| !is_pitch(w)) {
        Some(i) if i + 1 < words.len() => {
            let end = name.find(words[i + 1]).unwrap_or(name.len());
            name[..end].trim_end()
        }
        _ => name,
    }
}

/// The reading, made at most once a frame, and the wind's recent past.
pub(crate) struct Source {
    shared: Shared,
    /// The organ shown, its layout, and the slot's generation it is of.
    organ: RefCell<Arc<Organ>>,
    layout: RefCell<Rc<Layout>>,
    generation: Cell<u32>,
    current: RefCell<Option<(Duration, Rc<Snapshot>)>>,
    traces: RefCell<Vec<VecDeque<f32>>>,
    /// The registration's text when the controller was last free.
    last_registration: RefCell<RegistrationText>,
    set_armed: Cell<bool>,
    /// The stop under the pointer, whose "why" the panel shows.
    focus: Cell<Option<usize>>,
    /// The organ library, while it is open, and what its foot line says.
    library: RefCell<Option<(Vec<Entry>, Option<Foot>)>>,
    /// Whether the demonstrations are open.
    demos: Cell<bool>,
    models: Cell<bool>,
    choosing_pedal: Cell<bool>,
    model_page: Cell<usize>,
    demo_page: Cell<usize>,
    /// Whether the sound panel is open, and on which page.
    sound: Cell<bool>,
    page: Cell<usize>,
    /// Whether MIDI learn is on: a control pressed on the console waits for
    /// a MIDI control rather than acting.
    learning: Cell<bool>,
    /// What learning waits to bind, as it was last frame.
    waiting: Cell<Option<crate::console::Action>>,
    /// What learning bound last, or why it could not.
    learned: RefCell<Option<String>>,
    /// The devices, as the application last said, and when it was asked;
    /// what the player asked of them since; whether the outputs are listed.
    devices: RefCell<Option<crate::devices::DevicesView>>,
    devices_asked: Cell<Option<(Duration, bool)>>,
    device_requests: RefCell<Vec<crate::devices::DeviceRequest>>,
    picking: Cell<Option<sound_page::Pick>>,
    /// The tour of the stops, while it plays.
    tour: RefCell<Option<Tour>>,
    /// The registrations of the piece playing, still to come.
    script: RefCell<Option<Script>>,
    /// The registrations demonstrations drew, and what the history calls
    /// them.
    named: Rc<RefCell<Vec<(u64, String)>>>,
}

impl Source {
    pub(crate) fn new(shared: Shared) -> Rc<Source> {
        let organ = shared.params.organ.organ();
        let layout = Rc::new(Layout::of(&organ));
        let generation = shared.params.organ.generation();
        let source = Rc::new(Source {
            shared,
            organ: RefCell::new(organ),
            layout: RefCell::new(layout),
            generation: Cell::new(generation),
            current: RefCell::new(None),
            traces: RefCell::default(),
            last_registration: RefCell::default(),
            set_armed: Cell::new(false),
            focus: Cell::new(None),
            library: RefCell::new(None),
            demos: Cell::new(false),
            models: Cell::new(false),
            choosing_pedal: Cell::new(false),
            model_page: Cell::new(0),
            demo_page: Cell::new(0),
            sound: Cell::new(false),
            page: Cell::new(0),
            learning: Cell::new(false),
            waiting: Cell::new(None),
            learned: RefCell::new(None),
            devices: RefCell::new(crate::devices::ask(&[], false)),
            devices_asked: Cell::new(None),
            device_requests: RefCell::default(),
            picking: Cell::new(None),
            tour: RefCell::new(None),
            script: RefCell::new(None),
            named: Rc::default(),
        });
        {
            let organ = source.organ();
            source.name_models(&organ);
        }
        source
    }

    pub(crate) fn shared(&self) -> &Shared {
        &self.shared
    }

    /// Whether Set is pressed.
    pub(crate) fn set_armed(&self) -> bool {
        self.set_armed.get()
    }

    /// Whether the organ library is open.
    pub(crate) fn library_open(&self) -> bool {
        self.library.borrow().is_some()
    }

    /// Open the demonstrations, or close them; the library closes.
    pub(crate) fn toggle_demos(&self) {
        self.demos.set(!self.demos.get());
        self.sound.set(false);
        self.models.set(false);
        self.set_learning(false);
        *self.library.borrow_mut() = None;
        self.refresh();
    }

    /// Open the registration models, or close them; the others close.
    pub(crate) fn toggle_models(&self) {
        self.models.set(!self.models.get());
        self.sound.set(false);
        self.demos.set(false);
        self.set_learning(false);
        *self.library.borrow_mut() = None;
        self.refresh();
    }

    /// Show page `n` of the models.
    pub(crate) fn model_page(&self, n: usize) {
        self.model_page.set(n);
        self.refresh();
    }

    /// What a keyboard switched to another manual now plays.
    fn route_text(&self, organ: &Organ) -> Option<String> {
        self.shared.telemetry.route().map(|(channel, divisions)| {
            let names: Vec<&str> = organ
                .divisions()
                .iter()
                .enumerate()
                .filter(|(i, _)| divisions & (1 << i) != 0)
                .map(|(_, d)| d.name.as_str())
                .collect();
            format!("Channel {} plays {}", channel + 1, names.join(" + "))
        })
    }

    /// The models the sustain pedal alternates, and which is drawn.
    fn pedal_view(&self, organ: &Organ) -> Option<PedalView> {
        let console = &self.shared.params.console;
        let (a, b) = console.pedal_pair()?;
        let drawn = self.shared.params.stop_mask();
        let on = [a, b].iter().position(|n| {
            console
                .model(*n)
                .is_some_and(|m| m.0 == drawn && drawn != 0)
        });
        Some(PedalView {
            first: crate::models::label(organ, a),
            second: crate::models::label(organ, b),
            on: on.map(|n| n as u8),
        })
    }

    /// Start choosing the two models the sustain pedal alternates; pressed
    /// again, the pedal goes back to sustaining.
    pub(crate) fn press_pedal_models(&self) {
        let console = &self.shared.params.console;
        if self.choosing_pedal.get() || console.pedal_choice() != (None, None) {
            self.choosing_pedal.set(false);
            console.set_pedal_choice(None, None);
        } else {
            self.set_learning(false);
            self.choosing_pedal.set(true);
        }
        self.refresh();
    }

    /// Have the models wait for keys, or draw again.
    pub(crate) fn assign_model_keys(&self, on: bool) {
        self.choosing_pedal.set(false);
        self.set_learning(on);
        self.refresh();
    }

    /// Press model `n`: wait for its key, or draw it.
    pub(crate) fn press_model(&self, n: usize) {
        if self.choosing_pedal.get() {
            let console = &self.shared.params.console;
            match console.pedal_choice() {
                (Some(first), _) if first != n => {
                    console.set_pedal_choice(Some(first), Some(n));
                    self.choosing_pedal.set(false);
                }
                (Some(_), _) => {}
                _ => console.set_pedal_choice(Some(n), None),
            }
            self.refresh();
            return;
        }
        if !self.learn(crate::console::Action::Model(n as u16)) {
            if let Ok(mut notes) = self.shared.notes.lock() {
                let _ = notes.push(crate::UiNote::Model(n as u16));
            }
        }
        self.refresh();
    }

    /// Play the demonstration in row `n`, or the tour; or stop it if it is
    /// the one playing.
    pub(crate) fn press_demo(&self, context: &manguebyte_plugin::editor::EditorContext, n: usize) {
        let playing = self.demo_playing();
        self.tour.borrow_mut().take();
        self.script.borrow_mut().take();
        demos::stop(&self.shared);
        if playing != Some(n) {
            if n == tour_row() {
                *self.tour.borrow_mut() = Some(Tour::new(context, Rc::clone(&self.named)));
            } else {
                demos::play(context, &self.shared, &self.organ(), &self.named, n);
                *self.script.borrow_mut() = Some(Script::new(context, Rc::clone(&self.named), n));
            }
        }
        self.refresh();
    }

    /// Show page `n` of the list of demonstrations.
    pub(crate) fn demo_page(&self, n: usize) {
        self.demo_page.set(n);
        self.refresh();
    }

    /// The row playing: a piece, as the audio thread says, or the tour.
    fn demo_playing(&self) -> Option<usize> {
        if self.tour.borrow().is_some() {
            return Some(tour_row());
        }
        self.shared
            .telemetry
            .demo()
            .map(usize::from)
            .filter(|n| *n < tour_row())
    }

    /// Ask the devices for something; the next frame carries it out.
    pub(crate) fn ask_devices(&self, request: crate::devices::DeviceRequest) {
        self.device_requests.borrow_mut().push(request);
        self.refresh();
    }

    /// List the outputs to choose one, or stop listing them.
    pub(crate) fn pick(&self, pick: Option<sound_page::Pick>) {
        self.picking.set(pick);
        if pick == Some(sound_page::Pick::Output) {
            // Listed afresh: one may have been plugged in.
            self.devices_asked.set(None);
        }
        self.refresh();
    }

    /// Ask the application about the devices, if it serves them: what the
    /// player asked at once; besides, a look for devices plugged in or
    /// pulled out each second, and the devices listed afresh every few
    /// seconds while the Audio page shows them.
    fn follow_devices(&self, now: Duration) {
        // Not served yet is asked again each second: the application may
        // start serving after the console opened.
        let showing =
            self.sound.get() && matches!(self.page.get(), sound_page::AUDIO | sound_page::MIDI);
        let requests = std::mem::take(&mut *self.device_requests.borrow_mut());
        let due = match self.devices_asked.get() {
            None => Some(showing),
            Some((at, described)) => {
                let since = now.saturating_sub(at);
                if showing && (!described || since >= Duration::from_secs(3)) {
                    Some(true)
                } else if since >= Duration::from_secs(1) {
                    Some(false)
                } else {
                    None
                }
            }
        };
        let describe = match due {
            Some(d) => d || !requests.is_empty(),
            None if requests.is_empty() => return,
            None => true,
        };
        if let Some(view) = crate::devices::ask(&requests, describe) {
            *self.devices.borrow_mut() = Some(view);
        }
        self.devices_asked.set(Some((now, describe)));
    }

    /// Turn the sound panel to page `n`; learning stops off the MIDI page.
    pub(crate) fn sound_page(&self, n: usize) {
        self.page.set(n);
        self.picking.set(None);
        if n != sound_page::MIDI {
            self.set_learning(false);
        }
        self.refresh();
    }

    /// Turn MIDI learn on or off.
    pub(crate) fn set_learning(&self, on: bool) {
        if self.learning.get() || on {
            self.shared.params.console.disarm();
        }
        self.learning.set(on);
        self.waiting.set(None);
        if on {
            self.learned.borrow_mut().take();
        }
        self.refresh();
    }

    /// While learning, a control pressed on the console waits for the MIDI
    /// control to bind to it, and does not act; returns whether it was
    /// taken so.
    pub(crate) fn learn(&self, action: crate::console::Action) -> bool {
        if !self.learning.get() {
            return false;
        }
        self.shared.params.console.arm(action);
        self.waiting.set(Some(action));
        self.learned.borrow_mut().take();
        self.refresh();
        true
    }

    /// Learn the key that switches the keyboard to `division`: learning
    /// starts, and the next key or controller moved is bound to it.
    pub(crate) fn learn_switch(&self, division: u16) {
        if !self.learning.get() {
            self.set_learning(true);
        }
        self.learn(crate::console::Action::Manual(division));
    }

    /// The manual switches most keyboards can spare: the top B plays the
    /// swell, the top C the great, both together both; on the first
    /// channel, the top of a five-octave keyboard.
    pub(crate) fn switches_on_top_keys(&self) {
        use crate::console::{Action, Binding, Source as Control};
        let [great, swell, _] = demos::parts(&self.organ());
        let console = &self.shared.params.console;
        for (note, division) in [(95, swell.0), (96, great.0)] {
            console.bind(Binding {
                source: Control::Key { channel: 0, note },
                action: Action::Manual(division.0),
            });
        }
        *self.learned.borrow_mut() = Some(
            "B6 now switches the keyboard to the swell, C7 to the great; both together play both"
                .into(),
        );
        self.refresh();
    }

    /// Forget the `n`th learned control, or every one.
    pub(crate) fn forget_controls(&self, n: Option<usize>) {
        let console = &self.shared.params.console;
        match n {
            None => console.clear_bindings(),
            Some(n) => {
                if let Some(b) = console.bindings().get(n) {
                    console.unbind(b.source);
                }
            }
        }
        self.refresh();
    }

    /// What MIDI learn shows, noticing a binding made since last frame.
    fn learn_view(&self, organ: &Organ) -> LearnView {
        let console = &self.shared.params.console;
        let armed = console.armed();
        if let (Some(action), None) = (self.waiting.get(), armed) {
            // The audio thread took a control for it.
            let name = sound_page::action_name(organ, action);
            let bound = console.bindings().into_iter().find(|b| b.action == action);
            *self.learned.borrow_mut() = Some(match bound {
                Some(b) => format!("{} now plays {name}", sound_page::control_name(b.source)),
                None => format!("Every control slot is taken; {name} was not bound"),
            });
            self.waiting.set(None);
        }
        let bindings = console.bindings();
        let switches = organ
            .divisions()
            .iter()
            .enumerate()
            .filter(|(_, d)| d.kind == caecilia_model::DivisionKind::Manual)
            .map(|(i, d)| {
                let key = bindings
                    .iter()
                    .find(|b| b.action == crate::console::Action::Manual(i as u16))
                    .map(|b| match b.source {
                        crate::console::Source::Key { note, .. } => note_name(note),
                        other => sound_page::control_name(other),
                    });
                (i as u16, d.name.clone(), key)
            })
            .collect();
        let route = self.route_text(organ);
        LearnView {
            on: self.learning.get(),
            waiting_for: armed.map(|a| sound_page::action_name(organ, a)),
            last: self.learned.borrow().clone(),
            switches,
            route,
            bindings: console
                .bindings()
                .into_iter()
                .map(|b| {
                    (
                        sound_page::control_name(b.source),
                        sound_page::action_name(organ, b.action),
                    )
                })
                .collect(),
        }
    }

    /// Open the sound panel, or close it; the others close.
    pub(crate) fn toggle_sound(&self) {
        self.sound.set(!self.sound.get());
        self.set_learning(false);
        self.demos.set(false);
        self.models.set(false);
        *self.library.borrow_mut() = None;
        self.refresh();
    }

    /// Open the organ library, looking for organs now, or close it.
    pub(crate) fn toggle_library(&self) {
        self.demos.set(false);
        self.models.set(false);
        self.sound.set(false);
        self.set_learning(false);
        let open = self.library_open();
        *self.library.borrow_mut() = if open {
            None
        } else {
            let playing = self.shared.params.organ.path();
            Some((scan(playing.as_deref()), None))
        };
        self.refresh();
    }

    /// The organ the library lists `n`th.
    pub(crate) fn library_entry(&self, n: usize) -> Option<Entry> {
        self.library
            .borrow()
            .as_ref()
            .and_then(|(entries, _)| entries.get(n).cloned())
    }

    /// What the library's foot line says: what went wrong loading an
    /// organ, or what to do instead.
    pub(crate) fn library_message(&self, message: Option<Foot>) {
        if let Some((_, slot)) = self.library.borrow_mut().as_mut() {
            *slot = message;
        }
        self.refresh();
    }

    /// Look for organs again, the library staying open: an organ opened
    /// from elsewhere is listed beside the others, marked as playing.
    pub(crate) fn rescan_library(&self) {
        if let Some((entries, message)) = self.library.borrow_mut().as_mut() {
            let playing = self.shared.params.organ.path();
            *entries = scan(playing.as_deref());
            *message = None;
        }
        self.refresh();
    }

    /// The stop under the pointer, if any.
    pub(crate) fn point_at(&self, stop: Option<usize>) {
        if self.focus.get() != stop {
            self.focus.set(stop);
            *self.current.borrow_mut() = None;
        }
    }

    /// Press or release Set.
    pub(crate) fn arm_set(&self, armed: bool) {
        self.set_armed.set(armed);
        // The next reading shows it.
        *self.current.borrow_mut() = None;
    }

    /// The light the console is in: the night's or the day's, as the
    /// session keeps it.
    pub(crate) fn look(&self) -> Look {
        if self.shared.params.console_day() {
            DAY
        } else {
            NIGHT
        }
    }

    pub(crate) fn organ(&self) -> Arc<Organ> {
        Arc::clone(&self.organ.borrow())
    }

    /// The next reading is read afresh: something changed this frame.
    pub(crate) fn refresh(&self) {
        *self.current.borrow_mut() = None;
    }

    /// Follow the organ the slot holds, if it changed: another organ, laid
    /// out again, its wind's past forgotten.
    /// Let the history call each model by its name on `organ`.
    fn name_models(&self, organ: &Organ) {
        for n in 0..crate::models::MODELS {
            let (mask, _) = crate::models::resolve(organ, n);
            name_registration(&self.named, mask, &crate::models::label(organ, n));
        }
    }

    fn follow_organ(&self) {
        let slot = &self.shared.params.organ;
        let generation = slot.generation();
        if generation == self.generation.get() {
            return;
        }
        let organ = slot.organ();
        *self.layout.borrow_mut() = Rc::new(Layout::of(&organ));
        self.name_models(&organ);
        *self.organ.borrow_mut() = organ;
        self.traces.borrow_mut().clear();
        self.generation.set(generation);
    }

    /// This frame's reading.
    pub(crate) fn get(&self, now: Duration) -> Rc<Snapshot> {
        if let Some((at, snapshot)) = self.current.borrow().as_ref() {
            if *at == now {
                return Rc::clone(snapshot);
            }
        }
        // The tour moves on with the console's clock.
        let done = self
            .tour
            .borrow_mut()
            .as_mut()
            .is_some_and(|t| !t.advance(now, &self.shared, &self.organ()));
        if done {
            self.tour.borrow_mut().take();
        }
        // So do the registrations of the piece playing.
        let done = self
            .script
            .borrow_mut()
            .as_mut()
            .is_some_and(|s| !s.advance(now, &self.shared, &self.organ()));
        if done {
            self.script.borrow_mut().take();
        }
        self.follow_devices(now);
        let snapshot = Rc::new(self.read());
        *self.current.borrow_mut() = Some((now, Rc::clone(&snapshot)));
        snapshot
    }

    fn read(&self) -> Snapshot {
        self.follow_organ();
        let params = &self.shared.params;
        let telemetry = &self.shared.telemetry;
        let organ = &self.organ();
        let stops = params.stop_mask();
        let couplers = params.coupler_mask();
        let console = &params.console;
        let general = console.current_general();
        let mut generals_set = [false; GENERALS];
        for (n, set) in generals_set.iter_mut().enumerate() {
            *set = console.general(n).is_some_and(|g| g != (0, 0));
        }
        let mut held = [0u128; 16];
        for (c, keys) in held.iter_mut().enumerate() {
            *keys = telemetry.held(c);
        }
        let tremulant = params.tremulant.value();

        // The wind, and its last two seconds.
        let mut traces = self.traces.borrow_mut();
        let chests: Vec<ChestReading> = organ
            .windchests()
            .iter()
            .take(TELEMETRY_CHESTS)
            .enumerate()
            .map(|(i, chest)| {
                if traces.len() <= i {
                    traces.push(VecDeque::with_capacity(TRACE));
                }
                let nominal = chest.nominal_pressure_pa / PA_PER_MM;
                let reported = telemetry.pressure_pa(i);
                // Before the first block the chest stands at its pressure.
                let now = if reported > 0.0 {
                    reported / PA_PER_MM
                } else {
                    nominal
                };
                let trace = &mut traces[i];
                if trace.len() == TRACE {
                    trace.pop_front();
                }
                trace.push_back(now);
                let trace: Vec<f32> = trace.iter().copied().collect();
                let (lo, hi) = trace
                    .iter()
                    .fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
                let swing = (hi - lo) / 2.0 / nominal.max(1e-3) * 100.0;
                let below = (nominal - now) / nominal.max(1e-3) * 100.0;
                let note = if tremulant && chest.has_tremulant && swing > 0.3 {
                    format!("tremulant \u{b1}{swing:.1} %")
                } else if below > 0.5 {
                    format!("\u{2212}{below:.1} % under the chord")
                } else {
                    "steady".into()
                };
                ChestReading {
                    name: self.chest_name(i),
                    nominal_mm: nominal,
                    now_mm: now,
                    trace,
                    note,
                }
            })
            .collect();
        drop(traces);
        let wind_steady = chests
            .iter()
            .all(|c| (c.now_mm - c.nominal_mm).abs() / c.nominal_mm.max(1e-3) < 0.04);

        // The registration, when the controller is free; else as it was.
        if let Ok(mut controller) = self.shared.controller.try_lock() {
            let engine = controller.engine();
            let focus = self.focus.get();
            let named = self.named.borrow();
            let text = registration_text(engine, organ, console, general, stops, focus, &named);
            *self.last_registration.borrow_mut() = text;
        }
        let (summary, history, why) = self.last_registration.borrow().clone();

        let temperament = TEMPERAMENT_NAMES
            .get(params.temperament.index())
            .copied()
            .unwrap_or("");
        let key = params.temperament_key.index();
        let tuning = if key == 0 {
            format!("{temperament} \u{b7} A {:.0}", params.pitch.value())
        } else {
            format!(
                "{temperament} on {} \u{b7} A {:.0}",
                KEY_NAMES.get(key).copied().unwrap_or(""),
                params.pitch.value()
            )
        };
        let cpu = match telemetry.late() {
            0 => format!(
                "CPU {:.0} % \u{b7} {} voices",
                (telemetry.load() * 100.0).max(0.0),
                telemetry.voices()
            ),
            late => format!(
                "CPU {:.0} % \u{b7} {late} late",
                (telemetry.load() * 100.0).max(0.0)
            ),
        };

        let playing = params.organ.path();
        let library = self
            .library
            .borrow()
            .as_ref()
            .map(|(entries, message)| LibraryView {
                entries: entries
                    .iter()
                    .map(|e| {
                        // One the instrument carries has no file, only its name.
                        let on = e.path == playing
                            && (e.path.is_some() || e.name == self.organ.borrow().name);
                        (e.name.clone(), on)
                    })
                    .collect(),
                message: message.clone(),
                folder: organs_folder().map_or_else(String::new, |f| f.display().to_string()),
            });

        let demos = self.demos.get().then(|| DemosView {
            page: self.demo_page.get(),
            playing: self.demo_playing(),
            tour: self.tour.borrow().as_ref().map(|t| {
                let n = t.at();
                let name = organ.stops().get(n).map_or("", |s| s.name.as_str());
                format!("{name} \u{b7} {} of {}", n + 1, organ.stops().len())
            }),
        });

        let models = self.models.get().then(|| {
            let console = &self.shared.params.console;
            let bindings = console.bindings();
            let drawn = self.shared.params.stop_mask();
            let learn = self.learn_view(organ);
            let numbers = crate::models::offered(console);
            let row_of = |n: usize| numbers.iter().position(|m| *m == n);
            let rows = numbers
                .iter()
                .map(|&n| {
                    let key = bindings
                        .iter()
                        .find(|b| b.action == crate::console::Action::Model(n as u16))
                        .map(|b| match b.source {
                            crate::console::Source::Key { note, .. } => note_name(note),
                            other => sound_page::control_name(other),
                        });
                    (crate::models::label(organ, n), key)
                })
                .collect();
            ModelsView {
                page: self.model_page.get(),
                rows,
                current: numbers.iter().position(|n| {
                    console
                        .model(*n)
                        .is_some_and(|m| m.0 == drawn && drawn != 0)
                }),
                assigning: learn.on,
                waiting: learn.waiting_for,
                pedal: {
                    let (first, second) = console.pedal_choice();
                    (first.and_then(row_of), second.and_then(row_of))
                },
                choosing_pedal: self.choosing_pedal.get(),
                numbers: numbers.clone(),
            }
        });

        let sound = self.sound.get().then(|| {
            SoundView::read(
                self,
                self.page.get(),
                self.learn_view(organ),
                self.devices.borrow().clone(),
                self.picking.get(),
            )
        });

        let route = self.route_text(organ);
        let pedal = self.pedal_view(organ);
        Snapshot {
            route,
            pedal,
            library,
            demos,
            models,
            sound,
            look: self.look(),
            organ: Arc::clone(organ),
            layout: Rc::clone(&self.layout.borrow()),
            drawn: (0..organ.stops().len())
                .map(|n| stops & (1 << n) != 0)
                .collect(),
            couplers: (0..organ.couplers().len())
                .map(|n| couplers & (1 << n) != 0)
                .collect(),
            tremulant,
            general,
            generals_set,
            set_armed: self.set_armed.get(),
            swell: params.swell.value(),
            held,
            chests,
            summary,
            history,
            why,
            tuning,
            wind_steady,
            cpu,
        }
    }

    /// A chest by the division it feeds, if one: "Récit" for "Récit chest".
    fn chest_name(&self, index: usize) -> String {
        let organ = &self.organ();
        let Some(chest) = organ.windchests().get(index) else {
            return String::new();
        };
        organ
            .divisions()
            .iter()
            .find(|d| d.windchests.first() == Some(&chest.id))
            .map_or_else(|| chest.name.clone(), |d| d.name.clone())
    }
}

/// How a step of the history reads: a general it matches, else what it
/// drew and retired.
fn step_label(
    organ: &Organ,
    console: &crate::console::ConsoleMemory,
    named: &[(u64, String)],
    state: &RegistrationState,
    before: Option<&RegistrationState>,
) -> String {
    let Some(before) = before else {
        return "Opening".into();
    };
    let stops = state.stops.to_mask();
    if state.couplers.is_empty() {
        if let Some((_, name)) = named.iter().rev().find(|(m, _)| *m == stops) {
            return name.clone();
        }
    }
    let couplers = state.couplers.iter().fold(0u32, |m, c| {
        m | 1u32.checked_shl(u32::from(c.0)).unwrap_or(0)
    });
    if let Some(n) = (0..GENERALS).find(|&n| {
        console
            .general(n)
            .is_some_and(|g| g != (0, 0) && g == (stops, couplers))
    }) {
        return format!("General {}", n + 1);
    }
    let name = |id: StopId| {
        organ
            .stops()
            .get(id.index())
            .map_or_else(String::new, |s| bare_name(&s.name).to_string())
    };
    let added: Vec<StopId> = state
        .stops
        .ids()
        .iter()
        .copied()
        .filter(|s| !before.stops.contains(*s))
        .collect();
    let removed: Vec<StopId> = before
        .stops
        .ids()
        .iter()
        .copied()
        .filter(|s| !state.stops.contains(*s))
        .collect();
    match (added.as_slice(), removed.as_slice()) {
        ([], []) => "Couplers".into(),
        ([one], []) => format!("+ {}", name(*one)),
        ([a, b], []) => format!("+ {}, {}", name(*a), name(*b)),
        ([], [one]) => format!("\u{2212} {}", name(*one)),
        ([], _) if state.stops.is_empty() => "Cancel".into(),
        _ => format!("+{} \u{2212}{}", added.len(), removed.len()),
    }
}

/// Why `stop` is drawn, or what would draw it.
fn why_for(
    engine: &RegistrationEngine,
    organ: &Organ,
    console: &crate::console::ConsoleMemory,
    label_of: &dyn Fn(usize) -> String,
    named: &[(u64, String)],
    stop: StopId,
) -> Why {
    let lead = organ
        .stops()
        .get(stop.index())
        .map_or_else(String::new, |s| s.name.clone());
    if !engine.state().stops.contains(stop) {
        let bit = 1u64.checked_shl(u32::from(stop.0)).unwrap_or(0);
        let rest = match (0..8).find(|&n| console.general(n).is_some_and(|g| g.0 & bit != 0)) {
            Some(n) => match FACTORY_GENERALS.get(n) {
                Some(g) => format!(" not drawn; General {} ({}) would draw it", n + 1, g.tag),
                None => format!(" not drawn; General {} would draw it", n + 1),
            },
            None => " not drawn; no factory general draws it".into(),
        };
        return Why {
            drawn: false,
            lead,
            rest,
        };
    }
    let explained = engine.explain(stop);
    let by = match explained.reason {
        Reason::NotEngaged | Reason::Direct => "drawn by hand".to_string(),
        Reason::SelectorMatch => "drawn by a selector".to_string(),
        Reason::PlenumPrincipal | Reason::PlenumMixture | Reason::PlenumReed => {
            "drawn for the plenum".to_string()
        }
        Reason::IntentPort => "drawn from another organ's registration".to_string(),
        Reason::SnapshotRecall => match label_of(explained.node).as_str() {
            l if l.starts_with("General") => format!("drawn by {l}"),
            "Opening" => "drawn as the organ opened".to_string(),
            l if named.iter().any(|(_, n)| n == l) => format!("drawn for {l}"),
            _ => "drawn from the host".to_string(),
        },
    };
    Why {
        drawn: true,
        lead,
        rest: format!(" {by}"),
    }
}

/// The registration panel's text: the summary, the way here and the way
/// on that redo would take, and why: the stop under the pointer if there
/// is one, else the last step's stops.
fn registration_text(
    engine: &RegistrationEngine,
    organ: &Organ,
    console: &crate::console::ConsoleMemory,
    general: Option<usize>,
    stops: u64,
    focus: Option<usize>,
    named: &[(u64, String)],
) -> RegistrationText {
    let drawn = stops.count_ones();
    let noun = if drawn == 1 { "stop" } else { "stops" };
    let summary = match general {
        Some(n) => {
            let tag = FACTORY_GENERALS.get(n).map(|g| g.tag);
            match tag {
                Some(tag) => format!("{drawn} {noun} drawn \u{b7} General {} ({tag})", n + 1),
                None => format!("{drawn} {noun} drawn \u{b7} General {}", n + 1),
            }
        }
        None => format!("{drawn} {noun} drawn"),
    };
    let nodes = engine.history();
    let here = engine.current_node();
    let mut path = vec![here];
    while let Some(parent) = path
        .last()
        .and_then(|&n| nodes.get(n))
        .and_then(|n| n.parent)
    {
        path.push(parent);
    }
    path.reverse();
    let label_of = |i: usize| {
        let node = &nodes[i];
        let before = node.parent.map(|p| &nodes[p].state);
        step_label(organ, console, named, &node.state, before)
    };
    // Four steps back at most, two forward along the branch redo follows.
    let back = path.len().saturating_sub(5);
    let mut history: Vec<Step> = path[back..]
        .iter()
        .rev()
        .enumerate()
        .map(|(d, &i)| Step {
            label: label_of(i),
            distance: -(d as i32),
        })
        .collect();
    history.reverse();
    let mut next = nodes.get(here).and_then(|n| n.last_child);
    for d in 1..=2 {
        let Some(i) = next else { break };
        history.push(Step {
            label: label_of(i),
            distance: d,
        });
        next = nodes.get(i).and_then(|n| n.last_child);
    }

    let mut why = Vec::new();
    let current = &nodes[here];
    if let Some(stop) = focus {
        why.push(why_for(
            engine,
            organ,
            console,
            &label_of,
            named,
            StopId(stop as u16),
        ));
    } else if let Some(parent) = current.parent {
        let before = &nodes[parent].state;
        for stop in current
            .state
            .stops
            .ids()
            .iter()
            .copied()
            .filter(|s| !before.stops.contains(*s))
            .take(2)
        {
            why.push(why_for(engine, organ, console, &label_of, named, stop));
        }
        for stop in before
            .stops
            .ids()
            .iter()
            .copied()
            .filter(|s| !current.state.stops.contains(*s))
            .take(2usize.saturating_sub(why.len()))
        {
            why.push(Why {
                drawn: false,
                lead: organ
                    .stops()
                    .get(stop.index())
                    .map_or_else(String::new, |s| s.name.clone()),
                rest: " retired".into(),
            });
        }
    } else {
        why.push(Why {
            drawn: false,
            lead: "The opening registration.".into(),
            rest: " Point at a stop to see why it is drawn, or what would draw it.".into(),
        });
    }
    (summary, history, why)
}
