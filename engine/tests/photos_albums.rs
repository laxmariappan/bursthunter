//! Album apply and undo (PRD P5, P6) against a pretend Photos. Nothing here runs `osascript`.

use std::cell::RefCell;
use std::io::{self, ErrorKind};

use bursthunter_engine::photos_albums::{
    self, AlbumId, AlbumKind, ApplyError, ApplyFailure, ApplyReport, AssetId, CHUNK, CreatedAlbum, Date, Pick, Script,
    ScriptError, ScriptOutput, ScriptRunner, add_script, create_script, delete_script, remove_empty, undo,
};

fn date() -> Date {
    Date::constant(2026, 12, 2)
}

fn ids(count: usize) -> Vec<AssetId> {
    numbered(0xA, count)
}

fn numbered(series: u32, count: usize) -> Vec<AssetId> {
    (0..count)
        .map(|n| format!("{series:X}0000000-0000-4000-8000-{n:012X}").parse().unwrap())
        .collect()
}

fn pick(keepers: &[AssetId], rejects: &[AssetId]) -> Pick {
    Pick {
        keepers: keepers.to_vec(),
        rejects: rejects.to_vec(),
    }
}

/// Apply of a single group.
fn apply(
    runner: &Fake,
    date: Date,
    rejects: &[AssetId],
    keepers: &[AssetId],
    record: impl FnMut(&CreatedAlbum) -> io::Result<()>,
) -> Result<ApplyReport, ApplyError> {
    photos_albums::apply(runner, date, &[pick(keepers, rejects)], record)
}

#[derive(Debug, PartialEq, Eq)]
enum Verb {
    Create,
    Add,
    Delete,
}

fn verb(script: &Script) -> Verb {
    if script.source().contains("make new album") {
        Verb::Create
    } else if script.source().contains("add foundItems") {
        Verb::Add
    } else {
        Verb::Delete
    }
}

type Answer = Box<dyn Fn(usize, &Script) -> Option<io::Result<ScriptOutput>>>;

/// Records every script. Succeeds, unless `answer` says otherwise for the call with that number.
struct Fake {
    calls: RefCell<Vec<Script>>,
    answer: Answer,
}

impl Fake {
    fn new(answer: impl Fn(usize, &Script) -> Option<io::Result<ScriptOutput>> + 'static) -> Self {
        Self {
            calls: RefCell::default(),
            answer: Box::new(answer),
        }
    }

    fn working() -> Self {
        Self::new(|_, _| None)
    }

    fn verbs(&self) -> Vec<Verb> {
        self.calls.borrow().iter().map(verb).collect()
    }
}

impl ScriptRunner for Fake {
    fn run(&self, script: &Script) -> io::Result<ScriptOutput> {
        let number = self.calls.borrow().len();
        self.calls.borrow_mut().push(script.clone());
        if let Some(answer) = (self.answer)(number, script) {
            return answer;
        }
        Ok(reply(&match verb(script) {
            Verb::Create => format!("ALBUM-{number}/L0/040\n{}", script.args()[0]),
            Verb::Add => String::new(),
            Verb::Delete => "deleted".to_owned(),
        }))
    }
}

fn reply(text: &str) -> ScriptOutput {
    ScriptOutput {
        success: true,
        stdout: format!("{text}\n"),
        stderr: String::new(),
    }
}

fn failure(number: i32) -> io::Result<ScriptOutput> {
    Ok(ScriptOutput {
        success: false,
        stdout: String::new(),
        stderr: format!("12:34: execution error: Photos got an error: something private ({number})\n"),
    })
}

fn album(id: &str, name: &str) -> CreatedAlbum {
    CreatedAlbum {
        id: AlbumId::try_from(id.to_owned()).unwrap(),
        name: name.to_owned(),
        kind: AlbumKind::Review,
    }
}

#[test]
fn builders_keep_the_script_constant_and_pass_data_as_arguments() {
    let review = create_script(AlbumKind::Review, date());
    assert_eq!(review.args(), ["BurstHunter \u{2013} Review 2026-12-02"]);
    let best = create_script(AlbumKind::Best, date());
    assert_eq!(best.args(), ["BurstHunter \u{2013} Best 2026-12-02"]);
    assert_eq!(review.source(), best.source());
    assert!(review.source().contains("repeat while takenNames contains albumName"));

    let id = AlbumId::try_from("0A1B/L0/040".to_owned()).unwrap();
    let assets = ids(450);
    let adds: Vec<_> = add_script(&id, &assets).collect();
    let sizes: Vec<_> = adds.iter().map(|s| s.args().len() - 1).collect();
    assert_eq!(sizes, [CHUNK, CHUNK, 50]);
    assert!(
        adds.iter()
            .all(|s| s.args()[0] == "0A1B/L0/040" && !s.source().contains("0A1B"))
    );
    let sent: Vec<_> = adds.iter().flat_map(|s| &s.args()[1..]).collect();
    assert_eq!(sent, assets.iter().map(AssetId::as_str).collect::<Vec<_>>());
    assert_eq!(add_script(&id, &[]).count(), 0);

    assert_eq!(delete_script(&id).args(), ["0A1B/L0/040"]);
}

#[test]
fn ids_that_are_not_plain_are_refused() {
    for text in [
        "",
        "A0000000-0000-4000-8000-00000000000",
        "A0000000-0000-4000-8000-000000000000/L0/001",
        "G0000000-0000-4000-8000-000000000000",
        "A0000000-0000-4000-8000-00000000000\"",
        "-e",
    ] {
        assert!(text.parse::<AssetId>().is_err(), "{text}");
    }
    for text in ["", "-e", "/x", "a b", "a\"b", "a\nb", "a\\b", &"a".repeat(129)] {
        assert!(AlbumId::try_from(text.to_owned()).is_err(), "{text:?}");
    }
    assert!(serde_json::from_str::<AlbumId>("\"x\\\" & y\"").is_err());
    let stored = album("0A1B/L0/040", "BurstHunter \u{2013} Review 2026-12-02");
    let json = serde_json::to_string(&stored).unwrap();
    assert_eq!(serde_json::from_str::<CreatedAlbum>(&json).unwrap(), stored);
}

#[test]
fn apply_creates_both_albums_and_records_each_before_adding_to_it() {
    let fake = Fake::new(|_, script| {
        // A second album of the day: Photos was given the next free name.
        (verb(script) == Verb::Create).then(|| Ok(reply(&format!("NEW/L0/040\n{} (2)", script.args()[0]))))
    });
    let mut recorded = Vec::new();
    let report = apply(&fake, date(), &ids(201), &numbered(0xB, 2), |album| {
        recorded.push((album.clone(), fake.calls.borrow().len()));
        Ok(())
    })
    .unwrap();

    use Verb::{Add, Create};
    assert_eq!(fake.verbs(), [Create, Add, Create, Add, Add]);
    assert_eq!(recorded.iter().map(|(_, calls)| *calls).collect::<Vec<_>>(), [1, 3]);
    let names: Vec<_> = report.albums.iter().map(|a| a.album.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "BurstHunter \u{2013} Best 2026-12-02 (2)",
            "BurstHunter \u{2013} Review 2026-12-02 (2)"
        ]
    );
    let counts: Vec<_> = report.albums.iter().map(|a| (a.requested, a.added)).collect();
    assert_eq!(counts, [(2, 2), (201, 201)]);
}

#[test]
fn no_album_is_made_for_nothing() {
    let fake = Fake::working();
    let report = apply(&fake, date(), &[], &ids(1), |_| Ok(())).unwrap();
    assert_eq!(report.albums.len(), 1);
    assert_eq!(report.albums[0].album.kind, AlbumKind::Best);
    assert!(
        apply(&Fake::working(), date(), &[], &[], |_| Ok(()))
            .unwrap()
            .albums
            .is_empty()
    );
}

#[test]
fn photos_that_are_not_found_are_reported() {
    let assets = ids(3);
    let gone = assets[1].clone();
    let lines = gone.as_str().to_owned();
    // The second add is the review album's.
    let fake = Fake::new(move |number, _| (number == 3).then(|| Ok(reply(&lines))));

    let report = apply(&fake, date(), &assets, &numbered(0xB, 1), |_| Ok(())).unwrap();

    assert_eq!(report.albums[1].added, 2);
    assert_eq!(report.albums[1].not_found, [gone]);
    assert!(report.left_alone.is_empty());
}

#[test]
fn rejects_are_only_added_when_photos_knows_a_keeper_of_their_group() {
    let keepers = numbered(0xB, 4);
    let rejects = ids(3);
    let picks = [
        pick(&keepers[0..1], &rejects[0..1]),
        pick(&keepers[1..3], &rejects[1..2]),
        pick(&keepers[3..4], &rejects[2..3]),
        pick(&[], &numbered(0xC, 1)),
    ];
    // The first keeper is gone, and one of the second group's two.
    let gone = format!("{}\n{}", keepers[0].as_str(), keepers[1].as_str());
    let fake = Fake::new(move |number, _| (number == 1).then(|| Ok(reply(&gone))));

    let report = photos_albums::apply(&fake, date(), &picks, |_| Ok(())).unwrap();

    assert_eq!(report.left_alone, [0, 3]);
    let added: Vec<_> = fake.calls.borrow()[3].args()[1..].to_vec();
    assert_eq!(added, [rejects[1].as_str(), rejects[2].as_str()]);
    assert!(!report.nothing_found());
}

#[test]
fn no_review_album_is_made_when_no_keeper_is_known_or_they_cannot_be_added() {
    let unknown = Fake::new(|_, script| (verb(script) == Verb::Add).then(|| Ok(reply(&script.args()[1..].join("\n")))));
    let report = apply(&unknown, date(), &ids(2), &numbered(0xB, 1), |_| Ok(())).unwrap();
    assert_eq!(report.albums.len(), 1);
    assert_eq!(report.albums[0].album.kind, AlbumKind::Best);
    assert_eq!(report.left_alone, [0]);
    assert_eq!(unknown.verbs(), [Verb::Create, Verb::Add]);

    let failing = Fake::new(|number, _| (number == 1).then(|| failure(-1712)));
    let error = apply(&failing, date(), &ids(2), &numbered(0xB, 1), |_| Ok(())).unwrap_err();
    assert_eq!(error.report.albums.len(), 1);
    assert_eq!(failing.verbs(), [Verb::Create, Verb::Add]);
}

#[test]
fn a_refused_permission_is_its_own_error() {
    let fake = Fake::new(|_, _| Some(failure(-1743)));
    let error = apply(&fake, date(), &ids(1), &ids(1), |_| Ok(())).unwrap_err();
    assert!(matches!(
        error.failure,
        ApplyFailure::Script(ScriptError::NotAuthorized)
    ));
    assert!(error.report.albums.is_empty());
    assert_eq!(fake.verbs(), [Verb::Create]);
}

#[test]
fn a_failure_part_way_reports_what_was_created() {
    for (answer, expected) in [
        (-1712, "did not respond"),
        (0, "did not respond"),
        (-10000, "(error -10000)"),
    ] {
        let fake = Fake::new(move |number, _| {
            (number == 4).then(|| match answer {
                0 => Err(ErrorKind::TimedOut.into()),
                number => failure(number),
            })
        });
        let error = apply(&fake, date(), &ids(500), &ids(1), |_| Ok(())).unwrap_err();
        assert!(error.to_string().contains(expected), "{error}");
        assert!(!error.to_string().contains("private"));
        assert_eq!(error.report.albums.len(), 2);
        let result = &error.report.albums[1];
        assert_eq!((result.requested, result.added), (500, 200));
        assert_eq!(fake.verbs().len(), 5);
    }
}

#[test]
fn unexpected_replies_are_errors() {
    for bad in [
        "no-linefeed",
        "id with space\nBurstHunter \u{2013} Review 2026-12-02",
        "A/L0/040\nHolidays",
    ] {
        let fake = Fake::new(move |_, _| Some(Ok(reply(bad))));
        let error = apply(&fake, date(), &[], &ids(1), |_| Ok(())).unwrap_err();
        assert!(
            matches!(error.failure, ApplyFailure::Script(ScriptError::BadReply)),
            "{bad}"
        );
    }
    let fake = Fake::new(|_, script| (verb(script) == Verb::Add).then(|| Ok(reply("something else"))));
    let error = apply(&fake, date(), &[], &ids(1), |_| Ok(())).unwrap_err();
    assert!(matches!(error.failure, ApplyFailure::Script(ScriptError::BadReply)));
    assert_eq!(error.report.albums.len(), 1);
}

#[test]
fn an_album_that_cannot_be_recorded_is_removed_again_and_gets_nothing() {
    for removable in [true, false] {
        let fake = Fake::new(move |_, script| (!removable && verb(script) == Verb::Delete).then(|| failure(-1712)));
        let error = apply(&fake, date(), &ids(3), &ids(1), |_| Err(io::Error::other("disk full"))).unwrap_err();
        assert!(matches!(error.failure, ApplyFailure::NotRecorded { removed, .. } if removed == removable));
        assert_eq!(error.report.albums.len(), usize::from(!removable));
        assert_eq!(fake.verbs(), [Verb::Create, Verb::Delete]);
        assert_eq!(fake.calls.borrow()[1].args(), ["ALBUM-0/L0/040"]);
    }
}

#[test]
fn undo_removes_by_id_and_says_what_happened_to_each() {
    let ours = "BurstHunter \u{2013} Review 2026-12-02";
    let albums = ["A", "B", "C", "D"].map(|id| album(id, ours));
    let fake = Fake::new(|number, _| match number {
        1 => Some(Ok(reply("gone"))),
        2 => Some(Ok(reply("renamed"))),
        3 => Some(failure(-1743)),
        _ => None,
    });

    let report = undo(&fake, &albums);

    assert_eq!(report.deleted, [albums[0].clone()]);
    assert_eq!(report.gone, [albums[1].clone()]);
    assert_eq!(report.renamed, [albums[2].clone()]);
    assert!(matches!(&report.failed[..], [(a, ScriptError::NotAuthorized)] if *a == albums[3]));
    // Only ids reach the script, never names.
    let sent: Vec<_> = fake.calls.borrow().iter().map(|s| s.args().to_vec()).collect();
    assert_eq!(sent, [["A"], ["B"], ["C"], ["D"]]);
}

#[test]
fn undo_runs_nothing_for_a_record_without_our_name() {
    let fake = Fake::working();
    let report = undo(&fake, &[album("A", "Holidays"), album("B", "BurstHunter - Review")]);
    assert_eq!(report.failed.len(), 2);
    assert!(fake.verbs().is_empty());
}

#[test]
fn albums_that_got_nothing_are_reported_and_can_be_removed() {
    let rejects = ids(CHUNK + 1);
    let keepers = numbered(0xB, 1);
    // As with another library open: Photos knows none of the photos.
    let other_library =
        Fake::new(|_, script| (verb(script) == Verb::Add).then(|| Ok(reply(&script.args()[1..].join("\n")))));
    let report = apply(&other_library, date(), &rejects, &keepers, |_| Ok(())).unwrap();
    assert!(report.nothing_found());

    let cleaner = Fake::working();
    let removed = remove_empty(&cleaner, &report);
    assert_eq!(removed.deleted.len(), 1);
    assert_eq!(cleaner.verbs(), [Verb::Delete]);

    // One album received its photo; the other nothing.
    let missing = rejects[0].as_str().to_owned();
    let fake = Fake::new(move |number, _| (number == 3).then(|| Ok(reply(&missing))));
    let report = apply(&fake, date(), &rejects[..1], &keepers, |_| Ok(())).unwrap();
    assert!(!report.nothing_found());
    let removed = remove_empty(&Fake::working(), &report);
    assert_eq!(removed.deleted, [report.albums[1].album.clone()]);
}

#[test]
fn an_album_whose_chunks_did_not_all_succeed_is_not_called_empty() {
    let fake = Fake::new(|number, script| match number {
        1 => Some(Ok(reply(&script.args()[1..].join("\n")))),
        2 => Some(failure(-1712)),
        _ => None,
    });
    let error = apply(&fake, date(), &[], &ids(CHUNK + 1), |_| Ok(())).unwrap_err();
    assert!(!error.report.nothing_found());
    let cleaner = Fake::working();
    assert!(remove_empty(&cleaner, &error.report).deleted.is_empty());
    assert!(cleaner.verbs().is_empty());
}
