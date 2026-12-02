# Manual tests on a real Mac

For what automated tests cannot check. Everything about a real Photos library is **unverified** until these pass. Do the steps in order, from the repository root.

## Safety first
- Start with a **small test library**: quit Photos, hold Option while opening it, choose Create New, name it `BurstHunter Test`, and import a few dozen unimportant photos, including a burst, a video, a hidden photo and a trashed one. Leave iCloud Photos off for it. Move to your main library only after steps 1-25 pass, and have a backup first.
- Never open or edit files inside a `.photoslibrary`. These steps only copy or list them.
- Album scripts act on **whichever library Photos has open**: check that before running one.
- Share only schema, counts and error numbers: never names, dates, places or ids.

Set these in the terminal (again after restarting it):
```sh
LIB="$HOME/Pictures/BurstHunter Test.photoslibrary"
S=engine/src/photos_albums/scripts
```

## Full Disk Access and reading
1. Without Full Disk Access for your terminal, run
   `cargo run --manifest-path engine/Cargo.toml --example photos_counts -- "$LIB" .bursthunter-data/photos-cache`.
   **Expected:** it says it is not allowed to read the library. (If it succeeds, note that no access was needed.)
2. In System Settings → Privacy & Security → Full Disk Access, allow the terminal, restart it, repeat step 1.
   **Expected:** the table is `ZASSET`, and counts are printed.
3. Compare the counts with Photos.
   **Expected:** `total` is the photos not in the trash, hidden ones included; `hidden` and `skipped_non_images` (videos) match; nothing in `refused_paths` or `unusable_rows`. Note any gap (burst stacks, shared albums, Shared with You).
4. `ls .bursthunter-data/photos-cache`, then use Photos.
   **Expected:** the folder is empty and the library works normally.
5. Quit Photos, then take a fingerprint of the library (prints one hash, no names), run step 1 again, and take it again:
   ```sh
   find "$LIB" -type f -exec stat -f '%N %z %m' {} + | LC_ALL=C sort | shasum
   ```
   **Expected:** the two hashes are equal: reading changed nothing. (If not, wait a few minutes for macOS's own photo services to settle and repeat.)
6. Run step 1 again while Photos is importing.
   **Expected:** it succeeds, or says the database kept changing.

## Photos schema
7. Copy the database:
   ```sh
   mkdir -p .bursthunter-data && D=$(mktemp -d "$PWD/.bursthunter-data/schema-probe.XXXXXX")
   cp "$LIB/database/Photos.sqlite"* "$D"/ && ls "$D"
   ```
   **Expected:** `Photos.sqlite` is there; with Photos open, `-wal` and `-shm` too (assumption: WAL mode).
8. `sqlite3 -readonly "$D/Photos.sqlite" '.schema ZASSET'`
   **Expected:** every column listed under "Photos schema" in `DECISIONS.md` exists, with number types for dates, sizes and flags and text types for UUID, directory and filename.
9. Counts only:
   ```sh
   sqlite3 -readonly "$D/Photos.sqlite" 'SELECT ZKIND, ZTRASHEDSTATE, ZHIDDEN, COUNT(*) FROM ZASSET GROUP BY 1,2,3;
     SELECT COUNT(*) FROM ZASSET WHERE ZDIRECTORY LIKE "/%";
     SELECT COUNT(*) FROM ZASSET WHERE date(ZDATECREATED + 978307200, "unixepoch") NOT BETWEEN "1990-01-01" AND date("now", "+1 day");'
   ```
   **Expected:** kinds 0 (photo) and 1 (video), flags 0 and 1 matching what you hid and trashed; 0 referenced files; 0 implausible dates (assumption: dates count from 2001).
10. Rendition suffixes, without names:
   ```sh
   find "$LIB/resources/derivatives" -type f | sed -E -n 's#.*/[0-9A-F-]{36}([_.][^/]*)$#\1#p' | sort | uniq -c
   ```
   **Expected:** mostly `.jpeg` suffixes such as `_1_105_c.jpeg`.
11. `rm -r "$D"`
    **Expected:** the copy is gone.

## Automation prompt and albums
12. Select one photo in Photos: `osascript -e 'tell application "Photos" to id of item 1 of (get selection)'`. Choose **Allow** at the prompt.
    **Expected:** macOS asks to let the terminal control Photos; the id has the form `<UUID>/L0/001`.
13. `osascript $S/create_album.applescript "BurstHunter – Review test"`, twice.
    **Expected:** each prints an album id and name; both albums appear in Photos, the second ending in ` (2)`.
14. `osascript $S/add_items.applescript '<first album id>' '<UUID from step 12, without /L0/001>' 00000000-0000-4000-8000-000000000000`
    **Expected:** only the zero UUID is printed (unknown items give error -1728); the photo is in the album.
15. By hand, make your own album with exactly the first album's name. Then `osascript $S/delete_album.applescript '<first album id>'`.
    **Expected:** `deleted`, with no confirmation dialog; your album and the photo are still there.
16. Run the same command again.
    **Expected:** `gone`.
17. Rename the second album to `Mine` and delete it by its id.
    **Expected:** `renamed`; it stays.
18. Give it its old name back, move it into a folder, delete it by its id.
    **Expected:** `deleted`, not `gone`.
19. Create one more album as in step 13, open another library in Photos, and delete by that id. Then reopen the test library and delete it again.
    **Expected:** `gone`, then `deleted`.
20. In System Settings → Privacy & Security → Automation, switch Photos off for the terminal, repeat step 13 once, then switch it back on.
    **Expected:** an error ending in `(-1743)`; no album.

## Local only (the app, now)
21. Start the release app (`cd app && cargo run --release`; setup in the README or `DECISIONS.md`), and in another terminal run `lsof -nP -iTCP -sTCP:LISTEN`. Stop the app after step 25, or now if M5 is not built.
    **Expected:** every BurstHunter line is on `127.0.0.1`, none on `*` or `0.0.0.0`. With `laravel dev`, only `127.0.0.1:8000` and `127.0.0.1:5173`.

## The app with Photos (after M5)
22. Without Full Disk Access for the app that runs BurstHunter: on Home (`/`), choose **Apple Photos**, enter the test library (the default is `~/Pictures/Photos Library.photoslibrary`) and add and scan it. Then grant access, restart, press **Retry**.
    **Expected:** first a screen asking for Full Disk Access in System Settings → Privacy & Security; after Retry the scan runs, shows progress and any "not downloaded" number, and `/libraries/{id}/review` shows the burst. Hidden and trashed photos and videos do not appear.
23. Reset the Automation permission (switch Photos off as in step 20), press **Apply**.
    **Expected:** a clear message about Automation, and nothing changed. After switching it on, Apply works.
24. Apply with more than 200 rejects.
    **Expected:** albums `BurstHunter – Review <date>` (all rejects) and `BurstHunter – Best <date>` (keepers) appear with the right counts; no photo is moved or deleted.
    Then delete the keeper of one burst in Photos (it goes to Recently Deleted) and apply to a fresh scan state without re-scanning.
    **Expected:** none of that burst is in the new review album, and the app says a group was left alone. (Assumption: `media item id` does not find a trashed photo.)
25. Press **Undo**.
    **Expected:** both albums are gone; your own albums and the library's photo count are unchanged.
    Apply once more, delete both albums by hand in Photos, then Undo.
    **Expected:** the albums are reported as not found, Home offers **Forget this batch**, and after confirming it the photos are up for review again.
25a. Re-scan: edit one photo in Photos (for example crop it), then press **Scan again**.
    **Expected:** the scan finishes, only the edited or new photos are analysed again, and your decisions on unchanged groups stay.

## Main library, optional
26. With a backup, repeat steps 1-5 and 22 (then 24-25) on your main library.
    **Expected:** as above. With "Optimize Mac Storage" on, `derivatives` is above 0. Re-scanning after editing one photo re-analyses it.

Record results, the macOS version and any difference in `DECISIONS.md`, and update `BLOCKERS.md`.
