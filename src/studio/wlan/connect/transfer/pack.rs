//! API 4. One gzip member contains the designs in manifest order.
//! USB names, guards and receipts always refer to the original design bytes.
use super::*;
use flate2::{Compression, write::GzEncoder};
use std::io::Write;

const MAX_FILES: usize = 8;
const MAX_BYTES: usize = 1024 * 1024;

pub(super) fn supported(list: &Value) -> bool {
    list["guardedWrites"] == true && list["gzipBatch"] == true
}

fn entry(report: &Report, before: &str) -> Value {
    json!({"path": report.path, "size": report.size, "if_sha256": before})
}

pub(super) fn single(
    list: &Value,
    report: &Report,
    guard: &str,
    bytes: &[u8],
) -> Option<(String, Vec<u8>)> {
    if !supported(list) || !(1024..=MAX_BYTES).contains(&bytes.len()) {
        return None;
    }
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(bytes).ok()?;
    let gzip = encoder.finish().ok()?;
    (gzip.len() < bytes.len()).then(|| (json!([entry(report, guard)]).to_string(), gzip))
}

impl SendSession<'_> {
    // The ordinary single-file path consumes this same listing on older devices.
    pub(in crate::wlan) fn supports_batch(&mut self, stop: &SendStop) -> bool {
        if self.listing.is_none() && !stop.requested() {
            if self.api.is_none() {
                self.api = cloud::account::session(&self.login.base, &self.login.device).ok();
            }
            if let Some(api) = &self.api {
                let url = format!("{DEVICES}/{}/files", self.id);
                self.listing = Report::default().read(api, &url, stop).ok();
            }
        }
        self.listing.as_ref().is_some_and(supported)
    }
}

impl Batch {
    // Plan on copies. Until the request starts, an invalid or oversized
    // design can fall back to the ordinary per-design path without replay.
    pub(in crate::wlan) fn try_pack(
        &mut self,
        session: &mut SendSession<'_>,
        start: usize,
        ext: &str,
        stop: &SendStop,
        mut prepare: impl FnMut(usize, &mut Report, usize) -> Option<(String, Vec<u8>)>,
        progress: impl Fn(usize, bool),
    ) -> Option<Vec<Result<String, String>>> {
        let api = session.api.as_ref()?;
        let mut listing = session.listing.clone()?;
        let mut manifest = Vec::new();
        let mut planned = Vec::new();
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        let mut total = 0;
        for i in start..start + MAX_FILES {
            if stop.requested() || self.previous(i, false).is_some() {
                break;
            }
            let mut r = self.reports.get(i).cloned().unwrap_or_default();
            let Some((stem, bytes)) = prepare(i, &mut r, MAX_BYTES - total) else {
                break;
            };
            if bytes.is_empty() || bytes.len() > MAX_BYTES - total {
                break;
            }
            let Ok(guard) = r.write_guard(&listing, &stem, ext) else {
                break;
            };
            if planned
                .iter()
                .any(|other: &Report| other.path.eq_ignore_ascii_case(&r.path))
            {
                break;
            }
            listing = r.confirmed_listing(listing)?;
            r.size = bytes.len();
            r.digest = sha256_hex(&bytes);
            r.attempt += 1;
            r.retries = 0;
            r.job = None;
            r.result = None;
            total += bytes.len();
            encoder.write_all(&bytes).ok()?;
            manifest.push(entry(&r, &guard));
            planned.push(r);
        }
        if planned.len() < 2 || stop.requested() {
            return None;
        }
        let gzip = encoder.finish().ok()?;
        let header = Value::Array(manifest).to_string();
        let url = format!("{DEVICES}/{}", session.id);
        let n = planned.len();
        let began = Instant::now();
        progress(n, false);
        // From here on, even a lost response must never cause a second PUT.
        for (i, report) in planned.into_iter().enumerate() {
            *self.entry(start + i) = report;
        }
        let reports = &mut self.reports[start..start + n];
        let result = upload(api, &url, reports, &header, &gzip, stop, || {
            progress(n, true)
        });
        if result.is_ok()
            && reports
                .iter()
                .all(|r| r.result.as_ref().is_some_and(Result::is_ok))
        {
            session.listing = Some(listing);
        } else {
            session.listing = None;
            session.api = None;
        }
        let fallback = result.err().unwrap_or_else(unconfirmed);
        Some(
            reports
                .iter_mut()
                .map(|r| {
                    r.elapsed = began.elapsed();
                    r.result
                        .get_or_insert_with(|| Err(fallback.clone()))
                        .clone()
                })
                .collect(),
        )
    }
}

pub(super) fn upload(
    api: &Api,
    url: &str,
    reports: &mut [Report],
    header: &str,
    bytes: &[u8],
    stop: &SendStop,
    queued: impl FnOnce(),
) -> Result<(), String> {
    if stop.requested() {
        return Err(stopped());
    }
    for r in reports.iter_mut() {
        r.stage = "upload";
        r.code = "no_job_id".into();
        r.checking = true;
    }
    let reply = api
        .call(
            "PUT",
            &format!("{url}/batch"),
            Some(("application/gzip", bytes)),
            &[("X-ZigZag-Files", header)],
        )
        .map_err(|e| {
            for r in reports.iter_mut() {
                r.result = Some(Err(r.upload_error(&e)));
            }
            unconfirmed()
        })?;
    let jobs = reply["jobs"]
        .as_array()
        .filter(|jobs| jobs.len() == reports.len())
        .ok_or_else(unconfirmed)?;
    for (r, job) in reports.iter_mut().zip(jobs) {
        if job["path"] != r.path || job["size"] != r.size {
            return Err(unconfirmed());
        }
        r.job = Some(
            job["id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or_else(unconfirmed)?
                .to_owned(),
        );
        r.stage = "receipt";
        r.code = "queued".into();
    }
    queued();
    let start = Instant::now();
    while let Some(delay) = receipt_delay(start.elapsed()) {
        if stop.requested() {
            break;
        }
        std::thread::sleep(if cfg!(test) {
            Duration::from_millis(5)
        } else {
            delay
        });
        let Some(pending) = reports.iter_mut().find(|r| r.checking) else {
            return Ok(());
        };
        let detail = pending.read(api, url, stop)?;
        for r in reports.iter_mut().filter(|r| r.checking) {
            match r.receipt(&detail) {
                Ok(false) => continue,
                Ok(true) => r.result = Some(Ok(r.path.clone())),
                Err(e) => r.result = Some(Err(e)),
            }
        }
        if reports.iter().all(|r| !r.checking) {
            return Ok(());
        }
    }
    Err(unconfirmed())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn individual_design_compression_is_optional_and_lossless() {
        let listing = json!({"guardedWrites":true,"gzipBatch":true,"files":[]});
        let report = Report {
            path: "badge.pes".into(),
            size: 4096,
            ..Default::default()
        };
        let bytes = vec![71; 4096];
        assert!(single(&json!({"guardedWrites":true}), &report, "absent", &bytes).is_none());
        assert!(single(&listing, &report, "absent", &bytes[..512]).is_none());
        assert!(single(&listing, &report, "absent", &vec![0; MAX_BYTES + 1]).is_none());
        let (header, compressed) = single(&listing, &report, "absent", &bytes).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&header).unwrap()[0]["size"],
            4096
        );
        let mut actual = Vec::new();
        flate2::read::GzDecoder::new(&compressed[..])
            .read_to_end(&mut actual)
            .unwrap();
        assert_eq!(actual, bytes);
    }

    #[test]
    fn partial_gzip_receipt_only_retries_unsaved_designs() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let login = Login {
            base: format!("http://{}", server.server_addr().to_ip().unwrap()),
            device: "sample".into(),
        };
        let mut session = SendSession::new(&login, "unit");
        session.api = Some(Api::new(&login.base));
        session.listing = Some(json!({"files":[],"gzipBatch":true,"guardedWrites":true}));
        let mut batch = Batch::default();
        let worker = std::thread::spawn(move || {
            for path in ["/v1/connect/devices/unit/batch", "/v1/connect/devices/unit"] {
                let mut req = server
                    .recv_timeout(Duration::from_secs(4))
                    .unwrap()
                    .unwrap();
                assert_eq!(req.url(), path);
                let posting = path.ends_with("/batch");
                assert_eq!(req.method().as_str(), if posting { "PUT" } else { "GET" });
                let mut data = Vec::new();
                req.as_reader().read_to_end(&mut data).unwrap();
                let reply = json!({"jobs":[
                    {"path":"test.pes","id":"pack.0","size":100,"state":if posting {"queued"} else {"done"}},
                    {"path":"test-2.pes","id":"pack.1","size":200,"state":if posting {"queued"} else {"failed"},"error":"full"}
                ]});
                req.respond(tiny_http::Response::from_string(reply.to_string()))
                    .unwrap();
            }
        });
        let sent = batch
            .try_pack(
                &mut session,
                0,
                "pes",
                &SendStop::default(),
                |i, _, _| (i < 2).then(|| ("test".into(), vec![65 + i as u8; 100 * (i + 1)])),
                |_, _| {},
            )
            .unwrap();
        worker.join().unwrap();
        assert_eq!(sent[0], Ok("test.pes".to_owned()));
        assert!(sent[1].is_err());
        assert!(batch.previous(0, false).is_some());
        assert!(batch.previous(1, false).is_none());
        assert!(!batch.checking() && session.listing.is_none());
    }
}
