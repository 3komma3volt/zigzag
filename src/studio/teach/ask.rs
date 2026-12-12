//! Talking to the teacher during a lesson, from its bar.
//!
//! The bar's speech bubble opens a field under its controls. What's sent
//! there pauses the lesson and goes to the teacher (the Agent panel's
//! conversation, kept with the rest of the chat) with what the lesson is
//! showing. The teacher then:
//! - answers: its words take the step's place on the bar, with Go on to
//!   carry on;
//! - changes the lesson from a step: `teach` with `from`, the design goes
//!   back to how it was before that step and the new steps replace the
//!   rest (one lesson still: one card, one video);
//! - or gives a new lesson: `teach` without `from`, as ever.
//!
//! A message typed in the Agent panel while a lesson is open goes the same
//! way.

use super::*;

/// The most of a lesson's steps (as given, in JSON) told to the teacher.
const STEPS_TOLD: usize = 8000;

/// `Ask::waiting`'s place in the chat until the message is found there
/// (sent at once, stopping what the teacher was at; or, where its turn
/// hadn't started yet, after that).
pub(crate) const QUEUED: usize = usize::MAX;

/// Where talking to the teacher stands, on the bar.
#[derive(Default)]
pub(crate) struct Ask {
    /// The field is open under the bar's controls.
    pub(crate) open: bool,
    /// What's being written in it.
    pub(crate) text: String,
    /// Put the keyboard in the field (it was just opened).
    pub(crate) focus: bool,
    /// The field, once drawn: whether it has the keyboard is asked of it.
    pub(crate) field: Option<egui::Id>,
    /// Sent, and the teacher's at it: what was asked, and how long the
    /// chat was when it was sent (its answer is what comes after); or
    /// [`QUEUED`] in place of that while it waits for the teacher to be
    /// done with what it's doing (sent then, with the lesson as it is).
    pub(crate) waiting: Option<(String, usize)>,
    /// Chat log length when a `QUEUED` question was submitted, so we never
    /// match an unrelated earlier chat turn if it is cancelled.
    pub(crate) waiting_floor: usize,
    /// The teacher answered in words (it didn't change the lesson): what
    /// was asked, and the answer, on the bar until the lesson goes on.
    pub(crate) reply: Option<(String, String)>,
    /// Every answer in words given in this lesson, oldest first (the last
    /// is `reply`'s, while that's up): paged back through on the bar.
    pub(crate) history: Vec<(String, String)>,
    /// The one of `history` the bar shows, paged back to; none: the last.
    pub(crate) page: Option<usize>,
}

/// Send whole steps nearest the current one. A single long drawing can
/// exceed the budget on its own, so keep its caption and action count.
fn lesson_context(steps: &[Step], at: usize) -> String {
    let full = Value::Array(steps.iter().map(|s| s.given.clone()).collect()).to_string();
    if full.len() <= STEPS_TOLD {
        return full;
    }
    let mut budget = STEPS_TOLD;
    let mut kept = Vec::new();
    let mut order: Vec<_> = (0..steps.len()).collect();
    order.sort_by_key(|i| i.abs_diff(at));
    for i in order {
        let step = &steps[i];
        let mut entry = serde_json::json!({"number": i+1, "step": step.given}).to_string();
        if entry.len() + 1 > budget {
            if i != at { continue; }
            entry = serde_json::json!({
                "number": i+1, "say": step.say.chars().take(300).collect::<String>(),
                "actions_omitted": step.acts.len()
            }).to_string();
        }
        budget -= entry.len() + 1;
        kept.push((i, entry));
    }
    kept.sort_by_key(|(i, _)| *i);
    let entries: Vec<_> = kept.into_iter().map(|(_, entry)| entry).collect();
    format!("Partial list of {} steps with original numbers. Unlisted steps are omitted. [{}]", steps.len(), entries.join(","))
}

#[test]
fn long_lesson_context_keeps_whole_steps_near_the_question() {
    use serde_json::json;
    let steps: Vec<_> = (1..=40).map(|i| json!({
        "say": format!("Step {i}"), "do": [{"type": "é".repeat(160)}]
    })).collect();
    let lesson = Lesson::parse(&json!({"steps":steps})).unwrap();
    let sent = lesson_context(&lesson.steps, 38);
    let entries: Value = serde_json::from_str(&sent[sent.find('[').unwrap()..]).unwrap();
    let entries = entries.as_array().unwrap();
    assert!(entries.len() < 40);
    assert!(entries.iter().any(|e| e["number"] == 39 && e["step"] == steps[38]));
    assert!(entries.iter().any(|e| e["number"] == 40));
}

impl Studio {
    /// What the teacher is told of the open lesson with a message about it.
    /// None where none is open here.
    pub(crate) fn teach_lesson_note(&self) -> Option<String> {
        let run = self.teach.open.as_ref()?;
        if self.teach.away || run.rec != self.session.rec {
            return None;
        }
        let n = run.lesson.steps.len();
        let at = run.at.min(n.saturating_sub(1));
        let where_ = match run.state {
            State::Done => format!("it has played through, all {n} steps"),
            State::Failed(_) => format!("it stopped at step {} of {n}, which couldn't be shown", at + 1),
            _ => format!("it's paused at step {} of {n}", at + 1),
        };
        let step = run.lesson.steps.get(at).map(|s| format!(" (step {}: \"{}\")", at + 1, s.say)).unwrap_or_default();
        let steps = lesson_context(&run.lesson.steps, at);
        let title = if run.lesson.title.is_empty() { String::new() } else { format!(" \"{}\"", run.lesson.title) };
        let n_after = n + 1;
        Some(format!(
            "A lesson{title} is open in the window: {where_}{step}. The person's message is about it. Its steps, as given: {steps}\n\
             If they say the lesson leaves out something they asked for, or that something in it is wrong or doesn't look right (\"I don't see fade fills\"), that's asking for it to be put right: change the lesson (below), adding the steps that do it; don't answer in words, or say you'll do it, without doing it. \
             To answer a question about it, reply in a sentence or two, and don't call teach: your answer is shown on the lesson's bar, where they go on from. \
             To change the lesson (another way of doing a step, another value, a part redone), call teach with `from`, the number of the first step to change (this one or an earlier one; one more than its last, {n_after}, to add steps after the last), and the steps from there: the design goes back to how it was before that step, the new steps replace it and the ones after it, and it stays the same lesson. \
             For an unrelated request while paused, ask the person to end the current lesson before starting another. Never discard unfinished steps to answer a question."
        ))
    }

    /// Whether talking to the teacher is on the lesson's bar now (a lesson
    /// shown here, not being made into a video).
    pub(crate) fn teach_bar_asks(&self) -> bool {
        self.teach.open.as_ref().is_some_and(|r| r.rec == self.session.rec)
            && !self.teach.away
            && self.teach.film.is_none()
            && self.teach.making.is_none()
    }

    /// The bar's field opened (the bar expanded, the lesson paused where it
    /// is, the keyboard in the field), or put away: its button, the tool
    /// strip's agent button, Cmd+K.
    pub(crate) fn teach_ask_toggle(&mut self) {
        let open = !self.teach.ask.open;
        self.teach.ask.open = open;
        self.teach.ask.focus = open;
        if open {
            self.teach.collapsed = false;
            self.teach_play(false);
        }
    }

    /// The bar's field: what's in it sent to the teacher, the lesson
    /// paused meanwhile.
    pub(crate) fn teach_ask_send(&mut self, ctx: &egui::Context) {
        let text = self.teach.ask.text.trim().to_string();
        if text.is_empty() || !self.teach.is_open() {
            return;
        }
        self.teach_play(false);
        let floor = self.agent.log.len();
        if self.agent.running() {
            // The teacher's at something else (more of the lesson, a
            // draft): that's stopped where it is, and this goes at once, in
            // the same chat, as the panel's Send Now does (what it did so
            // far stays). Its place in the chat is found once it's there.
            self.agent.queued.push(text.clone());
            let k = self.agent.queued.len() - 1;
            self.send_queued_now_with(k, ctx, false);
            self.teach.ask.text.clear();
            self.teach.ask.reply = None;
            self.teach.ask.page = None;
            self.teach.ask.waiting_floor = floor;
            self.teach.ask.waiting = Some((text, QUEUED));
            return;
        }
        let start = floor;
        let written = std::mem::replace(&mut self.agent.prompt, text.clone());
        self.agent_send_with(ctx, false);
        if self.agent.prompt.is_empty() {
            // Sent.
            self.agent.prompt = written;
            self.teach.ask.text.clear();
            self.teach.ask.reply = None;
            self.teach.ask.page = None;
            self.teach.ask.waiting = Some((text, start));
        } else if self.agent.held.is_some() {
            // Waiting for the stitches: the question goes when they're in,
            // and what's in the panel's box waits beside it, theirs again
            // after (it isn't sent in the question's place).
            self.agent.set_aside = Some(written);
            self.teach.ask.text.clear();
            self.teach.ask.reply = None;
            self.teach.ask.page = None;
            self.teach.ask.waiting_floor = floor;
            self.teach.ask.waiting = Some((text, QUEUED));
        } else {
            // (Not sent: another document's turn. What they wrote stays in
            // the field.)
            self.agent.prompt = written;
        }
    }

    /// Each frame: the teacher's answer, once its turn is over, on the bar
    /// (unless it changed the lesson, which is its answer).
    pub(crate) fn teach_ask_tick(&mut self) {
        let Some(run) = &self.teach.open else { return };
        if self.teach.away || run.rec != self.session.rec {
            return;
        }
        let Some((asked, start)) = &self.teach.ask.waiting else { return };
        if *start == QUEUED {
            // Still waiting its turn; or sent: its answer is what comes
            // after it in the chat.
            if self.agent.queued.iter().any(|q| q == asked) || self.agent.held.is_some() {
                return;
            }
            let floor = self.teach.ask.waiting_floor.min(self.agent.log.len());
            let at = self
                .agent
                .log
                .get(floor..)
                .unwrap_or_default()
                .iter()
                .rposition(|e| matches!(e, crate::agent::Entry::You(t) if t.contains(asked.as_str())))
                .map(|rel| floor + rel);
            let asked = asked.clone();
            // (Not sent after all: back in the panel's box, for them.)
            self.teach.ask.waiting = at.map(|i| (asked, i));
            return;
        }
        if self.agent.running() {
            return;
        }
        let said: Vec<&str> = self
            .agent
            .log
            .get(*start..)
            .unwrap_or_default()
            .iter()
            .filter_map(|e| match e {
                crate::agent::Entry::Said(t) => Some(t.trim()),
                crate::agent::Entry::Error(t) => Some(t.trim()),
                _ => None,
            })
            .filter(|t| !t.is_empty())
            .collect();
        let answer = said.last().map(|t| t.to_string());
        let asked = asked.clone();
        self.teach.ask.waiting = None;
        if let Some(answer) = answer
            && self.teach.is_open()
        {
            self.teach.ask.history.push((asked.clone(), answer.clone()));
            self.teach.ask.page = None;
            self.teach.ask.reply = Some((asked, answer));
        }
    }

    /// `teach` with `from`: the open lesson changed from step `from` (one
    /// up), the design back to how it was before that step, `lesson`'s
    /// steps in place of it and the ones after. The step it goes on from.
    pub(crate) fn teach_from(&mut self, from: usize, lesson: Lesson) -> Result<usize, String> {
        let gone = "No lesson is open here to change: call teach without `from`, for a new one.";
        let Some(run) = &self.teach.open else { return Err(gone.into()) };
        if self.teach.away || run.rec != self.session.rec || self.teach.film.is_some() || self.teach.making.is_some() {
            return Err(gone.into());
        }
        let n = run.lesson.steps.len();
        if from == 0 || from > n + 1 {
            return Err(format!("`from` is a step of the lesson, 1 to {n} (or {} to add steps after its last).", n + 1));
        }
        let k = from - 1;
        if k > run.at && matches!(run.state, State::Failed(_)) {
            return Err(format!("The lesson stopped at step {}. Correct that step or an earlier one first.", run.at + 1));
        }
        // The design before step `k`: kept from when it was shown, or the
        // design as it is, where it hasn't been yet.
        let kept = run.before.iter().position(|(step, _)| *step == k);
        let shown = k < run.at || (k == run.at && matches!(run.state, State::Acting(_)));
        if kept.is_none() && shown {
            return Err(format!(
                "Step {from} can't be gone back to (the design as it was before it wasn't kept: the lesson was taken out of Split since). Give the changed steps from step {} on.",
                run.at + 1
            ));
        }
        let mut r = self.teach.open.take().unwrap();
        // An edit to a future step changes the queue, never the cursor.
        // A paused drag must retain its pointer and unfinished operations.
        let future = k > r.at;
        if !future {
            r.let_go(0.0);
            self.teach.file = None;
        }
        if let Some(i) = kept.filter(|_| !future) {
            // (On the teacher's copy, beside the person's own design.)
            self.teach_side(true);
            self.teach_restore(&r.before[i].1);
            r.before.truncate(i);
        }
        r.lesson.steps.truncate(k);
        r.lesson.steps.extend(lesson.steps);
        r.took.truncate(k);
        r.nothing.truncate(k);
        r.ended.retain(|end| end.step < k);
        if !future {
            r.at = k;
            r.state = State::Gap(0.0);
            r.mark = None;
            r.tip = None;
        } else if matches!(r.state, State::Idle) {
            r.state = State::Gap(0.0);
        }
        r.more = lesson.more.then(std::time::Instant::now);
        r.playing = !self.teach.start_paused;
        r.frozen = false;
        r.rush = false;
        self.teach.menus |= r.lesson.steps.iter().flat_map(|s| &s.acts).any(|a| matches!(&a.what, What::Menu(path, ..) if path[0] != APP_MENU));
        self.teach.open = Some(r);
        self.teach.ask.waiting = None;
        self.teach.ask.reply = None;
        self.teach.ask.page = None;
        // (The message is answered with this lesson: steps given after
        // these, its `more`, are more of it, with its card, not a lesson
        // of their own.)
        self.teach.asked_anew = false;
        // (The lesson as it is now, for its card.)
        self.teach_keep();
        Ok(k)
    }
}
