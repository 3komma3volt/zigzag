//! A complete picture lesson uses the tracer's points directly. The agent
//! supplies the explanation and any finishing steps. The saved lesson is
//! ordinary UI actions and does not need this in-memory plan to replay.
use super::*;
use reference::{Hint, Read};
use serde_json::json;
use std::path::Path;

pub(super) struct Drawing {
    id: String,
    tab: u32,
    steps: Vec<Value>,
}

impl Studio {
    pub(super) fn prepare_drawing(&mut self, path: &Path, shapes: &[Read], list: &[Value]) -> Value {
        self.teach.drawing = None;
        let mut steps = vec![json!({"do":[{"menu":"File > Import Reference Image...", "file":path}]})];
        let mut parts = Vec::new();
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
                    let (points, corners) = if shape.extras.is_empty() {
                        (shape.points.clone(), shape.corners.clone())
                    } else {
                        let (p, c) = reference::fit_points(&shape.outline);
                        (p.iter().map(|q| [q.x / 10., q.y / 10.]).collect(), c)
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
            // Keep the outline together. A full 24-point path can leave
            // no room in this step for the camera and thread picker.
            if actions.len() > Lesson::ACTS {
                let setup = actions.drain(..2).collect::<Vec<_>>();
                steps.push(json!({"say":tr("Zoom in to place the points accurately."),"do":setup}));
            }
            steps.push(json!({"do":actions, "_drawing_part":i+1, "_anchors":anchors,"_bounds":shape.bbox}));
            parts.push(json!({"n":i+1,"tool":tool,"thread":thread}));
        }
        if parts.is_empty() || steps.len() > Lesson::STEPS {
            return Value::Null;
        }
        let id = crate::history::new_id();
        let description = json!({
            "id":id, "parts":parts, "same_thread":combined,
            "how":"For a complete picture pass reference_drawing to teach as {id, captions}. Supply one caption for importing the picture, then one short caption per entry of parts in order. Each part is drawn directly with the listed tool. Same-thread cuts are already included. Use draft true. Put only additional finishing steps, such as Fade, in steps. Do not repeat the import, points or colors.",
            "captions_needed":parts.len()+1
        });
        self.teach.drawing = Some(Drawing {
            id,
            tab: self.session.rec,
            steps,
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
        let mut steps = plan.steps.clone();
        let count = steps.iter().filter(|s| s.get("say").is_none()).count();
        let captions = request["captions"]
            .as_array()
            .filter(|a| a.len() == count)
            .ok_or_else(|| {
                format!("Supply {count} captions, one for the import and one for every listed part in order.")
            })?;
        for (s, c) in steps.iter_mut().filter(|s| s.get("say").is_none()).zip(captions) {
            s["say"] = c.clone();
        }
        if let Some(extra) = args.get("steps") {
            steps.extend_from_slice(extra.as_array().ok_or("steps must be an array")?);
        }
        let mut expanded = args.clone();
        expanded.as_object_mut().unwrap().remove("reference_drawing");
        expanded["steps"] = json!(steps);
        Ok(Some(expanded))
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
        let mut actions = steps.flat_map(|s| s["do"].as_array().into_iter().flatten());
        if !actions.any(|a| &a["file"] == import) {
            return None;
        }
        let mut missing = Vec::new();
        let mut used = std::collections::HashSet::new();
        for step in &plan.steps {
            let Some(n) = step["_drawing_part"].as_u64() else {
                continue;
            };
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
        let Some((_, before)) = run.before.iter().find(|(k, _)| *k == run.at) else {
            return Ok(());
        };
        let doc = &self.ed.doc;
        let missed = || {
            format!(
                "Reference part {n} did not create the expected outline. Zoom in and redraw this part before continuing."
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
