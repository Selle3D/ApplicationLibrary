use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use applib_sources::{Error as SourceError, Source};
use applib_types::{App, Found, Known, Scan, Status, status};

use crate::{Program, Result, Say, latest, when};

impl Program {
    /// Asks every source for the newest version of what is kept from it. One application
    /// that fails is told as such and does not stop the others.
    pub fn scan(&self, say: Say<'_>) -> Result<Scan> {
        let (apps, unread) = self.library.apps()?;
        let total = apps.len();
        let before = self.library.scan().ok().flatten().unwrap_or_default();
        let done = AtomicUsize::new(0);
        let results = Mutex::new((Vec::new(), Vec::new()));
        std::thread::scope(|s| {
            for source in &self.sources {
                let mine: Vec<&App> = apps.iter().filter(|a| a.source == source.kind()).collect();
                if mine.is_empty() {
                    continue;
                }
                let (done, results, before) = (&done, &results, &before);
                s.spawn(move || {
                    let stale = source.refresh().err().map(|e| e.to_string());
                    let next = AtomicUsize::new(0);
                    let stop = AtomicBool::new(false);
                    std::thread::scope(|s| {
                        for _ in 0..source.at_once().min(mine.len()) {
                            s.spawn(|| {
                                while let Some(app) = mine.get(next.fetch_add(1, Ordering::Relaxed))
                                {
                                    let mut bad = Vec::new();
                                    let mut found = match &stale {
                                        Some(why) => all(app, Status::Failed, Some(why)),
                                        None => self.look(&**source, app, &stop, before, &mut bad),
                                    };
                                    let known = latest(app, before).map(|(version, at)| Known {
                                        version: version.into(),
                                        at: at.into(),
                                    });
                                    for f in found.iter_mut().filter(|f| f.latest.is_none()) {
                                        f.known = known.clone();
                                    }
                                    self.missing_icon(app);
                                    let mut r =
                                        results.lock().unwrap_or_else(PoisonError::into_inner);
                                    r.0.extend(found);
                                    r.1.extend(bad);
                                    drop(r);
                                    let n = done.fetch_add(1, Ordering::Relaxed) + 1;
                                    say(format!("Scanned {n} of {total}: {}", app.name).into());
                                }
                            });
                        }
                    });
                });
            }
        });
        let (results, bad) = results.into_inner().unwrap_or_else(PoisonError::into_inner);
        Ok(self.library.update_scan(|scan| {
            *scan = Scan {
                at: when::now(),
                by: when::who(),
                results,
                problems: unread.into_iter().map(|p| p.what).chain(bad).collect(),
            };
        })?)
    }

    /// What the source has for an application. `problems` gets the records of its versions
    /// that do not read and are not the reason of a result.
    fn look(
        &self,
        source: &dyn Source,
        app: &App,
        stop: &AtomicBool,
        before: &Scan,
        problems: &mut Vec<String>,
    ) -> Vec<Found> {
        // Asking on would only make the block last longer.
        if stop.load(Ordering::Relaxed) {
            let why = SourceError::RateLimited.to_string();
            return all(app, Status::Failed, Some(&why));
        }
        let versions = match source.versions(&app.id) {
            Ok(v) => v,
            Err(SourceError::NotFound(_)) => return all(app, Status::NotFound, None),
            Err(e) => {
                if matches!(e, SourceError::RateLimited) {
                    stop.store(true, Ordering::Relaxed);
                }
                return all(app, Status::Failed, Some(&e.to_string()));
            }
        };
        let (mut media, bad) = self.media(app);
        media.sort_by(|(_, a), (_, b)| a.downloaded_at.cmp(&b.downloaded_at));
        let Some(latest) = versions.first() else {
            return all(app, Status::NotFound, None);
        };
        let found: Vec<Found> = app
            .variants
            .iter()
            .map(|variant| {
                let held: Vec<String> = media
                    .iter()
                    .filter(|(_, m)| m.variant == *variant)
                    .map(|(_, m)| m.version.clone())
                    .collect();
                let mut status = status(&versions, &held);
                let (mut reason, mut released) = (None, None);
                if status == Status::Update
                    && let Some(why) = self.damaged(app, latest, variant, &bad)
                {
                    status = Status::Failed;
                    reason = Some(why);
                }
                if status == Status::Update {
                    // Never offer an MSI's update that is only out as an EXE.
                    match source.offers(&app.id, latest, variant) {
                        Ok(Some(offer)) => released = offer.released,
                        Ok(None) => {
                            status = Status::Failed;
                            reason =
                                Some(format!("{latest} is out, but not as {}", variant.label()));
                        }
                        Err(e) => {
                            status = Status::Failed;
                            reason = Some(e.to_string());
                        }
                    }
                }
                if status == Status::UpToDate {
                    // Asked for once: a version's date does not change.
                    let known = before.results.iter().find(|f| {
                        app.is(f.source, &f.id)
                            && f.variant == *variant
                            && f.latest.as_ref() == Some(latest)
                    });
                    released = known.and_then(|f| f.released.clone()).or_else(|| {
                        let offer = source.offers(&app.id, latest, variant).ok()??;
                        offer.released
                    });
                }
                Found {
                    source: app.source,
                    id: app.id.clone(),
                    variant: variant.clone(),
                    latest: Some(latest.clone()),
                    known: None,
                    released,
                    status,
                    reason,
                }
            })
            .collect();
        problems.extend(
            bad.into_iter()
                .map(|p| p.what)
                .filter(|p| found.iter().all(|f| f.reason.as_ref() != Some(p))),
        );
        found
    }
}

/// The same answer for every variant of an application.
fn all(app: &App, status: Status, reason: Option<&str>) -> Vec<Found> {
    app.variants
        .iter()
        .map(|variant| Found {
            source: app.source,
            id: app.id.clone(),
            variant: variant.clone(),
            latest: None,
            known: None,
            released: None,
            status,
            reason: reason.map(String::from),
        })
        .collect()
}
