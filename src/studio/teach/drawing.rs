//! A complete picture lesson uses the tracer's points directly. The agent
//! supplies the explanation and any finishing steps. The saved lesson is
//! ordinary UI actions and does not need this in-memory plan to replay.
use super::*;
use reference::{Hint, Read};
use serde_json::json;
use std::path::Path;

/// The most steps a picture is drawn in: the rest of a lesson's
/// ([`Lesson::MOST`]) are for finishing it, a fade or a stitch type.
const PICTURE_STEPS: usize = 45;

pub(super) struct Drawing {
    id: String,
    tab: u32,
    steps: Vec<Value>,
    parts: Vec<Value>,
}

impl Drawing {
    #[cfg(test)]
    pub(super) fn steps_len(&self) -> usize {
        self.steps.len()
    }

    /// Its last part given a point too few.
    #[cfg(test)]
    pub(super) fn spoil(&mut self) {
        let acts = self.steps.last_mut().unwrap()["do"].as_array_mut().unwrap();
        let j = acts.iter().position(|a| a["click"]["mm"].is_array()).unwrap();
        acts.remove(j + 1);
    }
}

impl Studio {
    pub(super) fn prepare_drawing(&mut self, path: &Path, shapes: &[Read], list: &[Value]) -> Value {
        self.teach.drawing = None;
        let mut steps = vec![json!({"do":[{"menu":"File > Import Reference Image...", "file":path}]})];
        let mut parts = Vec::new();
        // Each part's steps, and its area.
        let mut drawn: Vec<(f64, Vec<Value>)> = Vec::new();
        let mut combined = Vec::new();
        // A Knife suggestion can join a small rear part to a larger
        // later outline. Draw the whole base first, then its details.
        let mut order = Vec::new();
        while order.len() < shapes.len() {
            let Some(i) = (0..shapes.len()).find(|i| {
                !order.contains(i) && shapes[*i].cut.as_ref().is_none_or(|(base, ..)| order.contains(base))
            }) else {
                return Value::Null;
            };
            order.push(i);
        }
        for i in order {
            let shape = &shapes[i];
            let Some(thread) = list[i]["thread"].as_str() else {
                return Value::Null;
            };
            // The base already spans the piece to be cut out. Cutting it
            // and sewing the same thread again loses fine edges.
            if let Some((base, ..)) = shape.cut.as_ref()
                && list[*base]["thread"] == thread
            {
                combined.push(json!({"part":i+1,"included_in":base+1}));
                continue;
            }
            let [x0, y0, x1, y1] = shape.bbox;
            let span = (x1 - x0).max(y1 - y0);
            let mut actions = vec![json!({"menu":"Edit > Deselect All"})];
            let zoom = span < 28.0;
            if zoom {
                actions.push(json!({"zoom":{"mm":[(x0+x1)/2.0,(y0+y1)/2.0],"across_mm":(span*1.9).max(5.0)}}));
            }
            // Repeated parts have their own points too. Drawing them in
            // place avoids dragging a selected highlight off its parent.
            let mut anchors = 0;
            let tool = match shape.hint {
                Hint::Rectangle => "Rectangle",
                Hint::Ellipse if shape.extras.is_empty() => "Ellipse",
                Hint::Line => "Pen",
                _ => "Curvature",
            };
            actions.push(json!({"tool":tool}));
            match tool {
                "Rectangle" | "Ellipse" => {
                    let [l, t, r, b] = shape.oval.unwrap_or(shape.bbox);
                    actions.push(json!({"drag":{"from":{"mm":[l,t]},"to":{"mm":[r,b]}}}));
                }
                _ => {
                    // (As read, unless its edge needs more points than one
                    // step has room for.)
                    let edge = shape.joined.as_ref().unwrap_or(&shape.outline);
                    let close = (tool == "Curvature" && edge.len() >= 3).then(|| reference::fit_closely(edge));
                    let (points, corners) = match close {
                        Some((p, c)) if !shape.extras.is_empty() || p.len() > shape.points.len() => {
                            (p.iter().map(|q| [q.x / 10., q.y / 10.]).collect(), c)
                        }
                        _ => (shape.points.clone(), shape.corners.clone()),
                    };
                    let Some(first) = points.first() else {
                        return Value::Null;
                    };
                    for (j, p) in points.iter().enumerate() {
                        let mut a = json!({"click":{"mm":p}});
                        if tool == "Curvature" && corners[j] {
                            a["alt"] = json!(true);
                        }
                        actions.push(a);
                    }
                    if tool == "Curvature" {
                        anchors = points.len();
                        actions.push(json!({"click":{"mm":first}}));
                    } else {
                        actions.push(json!({"key":"Escape"}));
                    }
                }
            }
            actions.extend([
                json!({"click":tr("Thread Color")}),
                json!({"click":thread}),
                json!({"key":"Escape"}),
            ]);
            if zoom {
                actions.push(json!({"menu":"View > Zoom to Fit"}));
            }
            // An outline longer than a step goes over several, the last of
            // them with the part's caption; the others say what they are.
            let (mut earlier, mut part) = (0, Vec::new());
            while actions.len() > Lesson::ACTS {
                // (Its zoom alone first, where that's enough.)
                let spare = actions.len() - Lesson::ACTS;
                let (n, say) = if zoom && earlier == 0 && spare <= 2 {
                    (2, tr("Zoom in to place the points accurately."))
                } else {
                    (Lesson::ACTS, tr("Click round the outline, point by point."))
                };
                let some = actions.drain(..n).collect::<Vec<_>>();
                part.push(json!({"say":say,"do":some}));
                earlier += 1;
            }
            part.push(json!({"do":actions, "_drawing_part":i+1, "_anchors":anchors,"_bounds":shape.bbox, "_earlier":earlier}));
            drawn.push((shape.area, part));
            parts.push(json!({"n":i+1,"tool":tool,"thread":thread}));
        }
        // A picture is done at so many steps: its smallest details are left
        // out for the rest to fit.
        let mut left_out = Vec::new();
        while drawn.len() > 1 && 1 + drawn.iter().map(|d| d.1.len()).sum::<usize>() > PICTURE_STEPS {
            let Some(k) = (0..drawn.len()).min_by(|&a, &b| drawn[a].0.total_cmp(&drawn[b].0)) else { break };
            drawn.remove(k);
            left_out.push(parts.remove(k)["n"].clone());
        }
        steps.extend(drawn.into_iter().flat_map(|d| d.1));
        if parts.is_empty() {
            return Value::Null;
        }
        let id = crate::history::new_id();
        // (Which step of which plan each is: how far a lesson given in
        // parts has got is read off its steps, whatever became of them.)
        for (k, s) in steps.iter_mut().enumerate() {
            s["_drawing"] = json!({ "id": id, "step": k });
        }
        let description = json!({
            "id":id, "parts":parts, "same_thread":combined, "too_small_to_fit":left_out,
            "how":"For a complete picture pass reference_drawing to teach as {id, captions}. Don't wait for every caption, and don't draft it: the first call has the captions for importing the picture and for the first two or three parts, one short caption each. ZigZag first tries the whole picture out of sight, and once every part draws as it should, shows these while you write the next three to six, in order, for the next call. Each answer says which parts come next. Each part is drawn directly with the listed tool and checked. Same-thread cuts are already included. Put only additional finishing steps, such as Fade, in steps, with the last captions. Do not repeat the import, points or colors.",
            "captions_needed":parts.len()+1
        });
        self.teach.drawing = Some(Drawing {
            id,
            tab: self.session.rec,
            steps,
            parts,
        });
        description
    }

    pub(super) fn expand_drawing(&self, args: &Value) -> Result<Option<Value>, String> {
        let Some(request) = args.get("reference_drawing").filter(|v| !v.is_null()) else {
            return Ok(None);
        };
        if args.get("from").is_some_and(|v| !v.is_null()) || flag(args, "show_draft") || flag(args, "stop") {
            return Err(
                "Start a new drawing with reference_drawing on its own, without from, show_draft or stop.".into(),
            );
        }
        let plan = self
            .teach
            .drawing
            .as_ref()
            .filter(|p| p.tab == self.session.rec && request["id"] == p.id)
            .ok_or(
                "This picture plan is no longer current here. Call reference_shapes again in the intended tab.",
            )?;
        let start = match request.get("from_part").filter(|v| !v.is_null()) {
            Some(n) => plan
                .steps
                .iter()
                .position(|s| s["_drawing_part"] == *n)
                // (With the steps its outline takes before it.)
                .map(|k| k - plan.steps[k]["_earlier"].as_u64().map_or(0, |n| n as usize))
                .ok_or("from_part is the `n` of one of reference_drawing.parts")?,
            None => self.drawing_reached(plan),
        };
        let rest = &plan.steps[start..];
        let left = rest.iter().filter(|s| s.get("say").is_none()).count();
        let captions = request["captions"].as_array().filter(|a| !a.is_empty() && a.len() <= left).ok_or_else(|| {
            format!(
                "Supply captions for the next steps of the picture, one each, {left} at most are left{}.",
                if start == 0 { ", the first for the import" } else { "" }
            )
        })?;
        let whole = captions.len() == left;
        if flag(args, "draft") && !(whole && start == 0) {
            return Err(format!("A draft is of the whole picture: {left} captions. To start sooner, leave draft out and give the first few."));
        }
        // As many of the plan's steps as there are captions for.
        let mut steps = Vec::new();
        let mut given = captions.iter();
        for s in rest {
            let mut s = s.clone();
            if s.get("say").is_none() {
                let Some(c) = given.next() else { break };
                s["say"] = c.clone();
            } else if given.len() == 0 {
                break;
            }
            steps.push(s);
        }
        if let Some(extra) = args.get("steps").and_then(Value::as_array).filter(|a| !a.is_empty()) {
            if !whole {
                return Err("Steps of your own go with the picture's last captions, once every part is drawn.".into());
            }
            steps.extend_from_slice(extra);
        }
        let mut expanded = args.clone();
        expanded.as_object_mut().unwrap().remove("reference_drawing");
        expanded["steps"] = json!(steps);
        if !whole {
            expanded["more"] = json!(true);
        }
        Ok(Some(expanded))
    }

    /// Every step of the picture whose first ones are `args`'s, to carry out
    /// out of sight before any is shown. None where `args` has them all, or
    /// isn't the start of one.
    pub(super) fn whole_drawing(&self, args: &Value) -> Option<Vec<Value>> {
        let plan = self.teach.drawing.as_ref().filter(|p| p.tab == self.session.rec)?;
        let given = args["steps"].as_array()?;
        let first = &given.first()?["_drawing"];
        if first["id"] != plan.id || first["step"] != 0 || given.len() >= plan.steps.len() {
            return None;
        }
        let mut steps = plan.steps.clone();
        for s in steps.iter_mut().filter(|s| s.get("say").is_none()) {
            s["say"] = json!("…");
        }
        Some(steps)
    }

    /// The step of `plan` the next captions are for: the one after the
    /// last the open lesson has (a step that stopped it is given again).
    fn drawing_reached(&self, plan: &Drawing) -> usize {
        let Some(run) = self.teach.open.as_ref().filter(|r| r.rec == self.session.rec) else { return 0 };
        let has = if !self.teach.asked_anew && self.teach_joins() { run.lesson.steps.len() } else { run.at.min(run.lesson.steps.len()) };
        let next = run.lesson.steps[..has]
            .iter()
            .filter(|s| s.given["_drawing"]["id"] == plan.id)
            .filter_map(|s| s.given["_drawing"]["step"].as_u64())
            .max()
            .map_or(0, |k| k as usize + 1);
        // (All of it drawn: asked for again, it's drawn again.)
        if next >= plan.steps.len() { 0 } else { next }
    }

    /// What's left of the picture the steps `args` are part of, for the
    /// agent to caption next.
    pub(super) fn drawing_next(&self, args: &Value) -> Option<String> {
        let plan = self.teach.drawing.as_ref().filter(|p| p.tab == self.session.rec)?;
        args["steps"].as_array()?.iter().any(|s| s["_drawing"]["id"] == plan.id).then_some(())?;
        let at = self.drawing_reached(plan);
        if at == 0 {
            return None;
        }
        let left: Vec<String> = plan.steps[at..]
            .iter()
            .filter_map(|s| s["_drawing_part"].as_u64())
            .map(|n| {
                let p = plan.parts.iter().find(|p| p["n"] == n);
                let of = |k: &str| p.and_then(|p| p[k].as_str()).unwrap_or_default().to_string();
                format!("part {n} ({}, {})", of("tool"), of("thread"))
            })
            .collect();
        let (first, more) = left.split_at(left.len().min(6));
        Some(format!(
            "Left of the picture: {}{}. Call teach now with reference_drawing: the same id, and captions for the next few of them in this order (a part you drew yourself instead: from_part says which comes after it).",
            first.join(", "),
            if more.is_empty() { String::new() } else { format!(" and {} more", more.len()) }
        ))
    }

    // Custom lessons can intentionally teach a subset. Report the gaps
    // to the teacher without forcing extra work into a partial lesson.
    pub(super) fn drawing_note<'a>(
        &self,
        steps: impl Iterator<Item = &'a Value>,
        drawn: &[rehearse::Drawn],
    ) -> Option<String> {
        let plan = self.teach.drawing.as_ref().filter(|p| p.tab == self.session.rec)?;
        let import = &plan.steps.first()?["do"][0]["file"];
        let steps: Vec<&Value> = steps.collect();
        if !steps.iter().flat_map(|s| s["do"].as_array().into_iter().flatten()).any(|a| &a["file"] == import) {
            return None;
        }
        // (A picture drawn in parts: those it's had so far.)
        let had: Vec<&Value> = steps.iter().filter(|s| s["_drawing"]["id"] == plan.id).map(|s| &s["_drawing_part"]).collect();
        let mut missing = Vec::new();
        let mut used = std::collections::HashSet::new();
        for step in &plan.steps {
            let Some(n) = step["_drawing_part"].as_u64() else {
                continue;
            };
            if !had.is_empty() && !had.contains(&&step["_drawing_part"]) {
                continue;
            }
            let b: [f64; 4] = serde_json::from_value(step["_bounds"].clone()).ok()?;
            let found = drawn.iter().enumerate().find(|(i, d)| {
                !used.contains(i)
                    && [d.x.0, d.y.0, d.x.1, d.y.1]
                        .iter()
                        .zip(b)
                        .all(|(x, y)| (x - y).abs() <= 1.0)
            });
            if let Some((i, _)) = found {
                used.insert(i);
            } else {
                missing.push(n.to_string());
            }
        }
        (!missing.is_empty()).then(||format!("Check reference parts {}. No matching outline bounds were found for them yet. For a full drawing, check for missing layers and shortened curves before finishing. Keep every point and only Alt-click the listed corners.",missing.join(", ")))
    }

    // A click accepted by the canvas is not proof it placed an anchor.
    // Run this check in rehearsal as well as live, before caching the step.
    pub(super) fn check_drawing_step(&self, run: &Run) -> Result<(), String> {
        let step = &run.lesson.steps[run.at].given;
        let Some(n) = step["_drawing_part"].as_u64() else {
            return Ok(());
        };
        let began = run.at.saturating_sub(step["_earlier"].as_u64().unwrap_or(0) as usize);
        let Some((_, before)) = run.before.iter().find(|(k, _)| *k == began) else {
            return Ok(());
        };
        let doc = &self.ed.doc;
        let missed = || {
            format!(
                "Reference part {n} did not create the expected outline. Zoom in and redraw this part before continuing, then go on with from_part for the part after it."
            )
        };
        if doc.shapes.len() != before.doc.shapes.len() + 1 {
            return Err(missed());
        }
        let old: std::collections::HashSet<_> = before.doc.shapes.iter().map(|s| s.uid).collect();
        let i = doc
            .shapes
            .iter()
            .position(|s| !old.contains(&s.uid))
            .ok_or_else(missed)?;
        let b = shape_bounds(&doc.shapes[i]);
        let bounds = [b.min.x, b.min.y, b.max.x, b.max.y].map(|v| v / 10.);
        let expected: [f64; 4] = serde_json::from_value(step["_bounds"].clone()).map_err(|_| missed())?;
        let tolerance = ((expected[2] - expected[0]).max(expected[3] - expected[1]) * 0.05).clamp(0.3, 1.2);
        if bounds.iter().zip(expected).any(|(a, b)| (a - b).abs() > tolerance) {
            return Err(missed());
        }
        if let Some(k) = step["_anchors"].as_u64().filter(|k| *k > 0) {
            let path = doc.edit_path(i).map_err(|_| missed())?;
            if path.len() != 1 || !path[0].closed || path[0].anchors.len() != k as usize {
                return Err(format!(
                    "Reference part {n} needs a closed path with {k} points. Check the zoom and all its points before continuing."
                ));
            }
        }
        Ok(())
    }
}
