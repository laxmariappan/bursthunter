# Manual tests on a real Mac

For what automated tests cannot check. Run from the repository root. Output may be shared only as shown here: schema and counts, never names, dates or UUIDs.

## Photos schema (T2.1, unverified)
1. In System Settings → Privacy & Security → Full Disk Access, allow your terminal, then restart it.
2. Copy the database (never open the original):
   ```sh
   mkdir -p .bursthunter-data && D=$(mktemp -d "$PWD/.bursthunter-data/schema-probe.XXXXXX")
   cp "$HOME/Pictures/Photos Library.photoslibrary/database/Photos.sqlite"* "$D"/
   ```
3. `sqlite3 -readonly "$D/Photos.sqlite" '.schema ZASSET'`: the columns listed under "Photos schema" in `DECISIONS.md` exist.
4. Counts only:
   ```sh
   sqlite3 -readonly "$D/Photos.sqlite" 'SELECT ZKIND, ZTRASHEDSTATE, ZHIDDEN, COUNT(*) FROM ZASSET GROUP BY 1,2,3;
     SELECT COUNT(*) FROM ZASSET WHERE ZDIRECTORY LIKE "/%";
     SELECT MIN(ZDATECREATED) > -1000000000, MAX(ZDATECREATED) < 1500000000 FROM ZASSET;'
   ```
   Kinds are 0 and 1, the flags 0 and 1, and the last line is `1|1`.
5. Rendition suffixes (prints suffixes and how often, no names). Expect mostly `.jpeg` ones such as `_1_105_c.jpeg`:
   ```sh
   find "$HOME/Pictures/Photos Library.photoslibrary/resources/derivatives" -type f |
     sed -E -n 's#.*/[0-9A-F-]{36}([_.][^/]*)$#\1#p' | sort | uniq -c
   ```
6. `rm -r "$D"`. Record the result and macOS version in `DECISIONS.md`.

## Reading a Photos library (T2.2, unverified)
1. `cargo run --manifest-path engine/Cargo.toml --example photos_counts -- "$HOME/Pictures/Photos Library.photoslibrary" .bursthunter-data/photos-cache`
2. `total` is close to the number of photos Photos shows, plus hidden ones; `skipped_non_images` close to the number of videos. Note any gap (shared albums, burst stacks, Shared with You).
3. With "Optimize Mac Storage" on, `derivatives` is above 0. A large `not_downloaded` or any `refused_paths` (unless you use referenced files) needs a look.
4. Run it again while Photos is open and importing: it succeeds, or says the database kept changing.
5. `ls .bursthunter-data/photos-cache` is empty, and Photos still opens the library normally.
6. Remove Full Disk Access, restart the terminal, run step 1: it says it is not allowed to read the library.

## Photos albums (T2.3, unverified)
These change albums in the library Photos has open; no photo is moved or deleted. Use two or three unimportant photos, or a test library. Do not share the ids printed.

```sh
S=engine/src/photos_albums/scripts
```
1. Select one photo in Photos, then `osascript -e 'tell application "Photos" to id of item 1 of (get selection)'`. macOS asks to let the terminal control Photos: allow. The id has the form `<UUID>/L0/001`.
2. `osascript $S/create_album.applescript "BurstHunter – Review test"` prints an album id and the name. Run it again: the second name ends in ` (2)`. Keep both ids.
3. `osascript $S/add_items.applescript '<first album id>' '<UUID of step 1, without /L0/001>' 00000000-0000-4000-8000-000000000000` prints only the zero UUID, and the photo is in the album. (A failure with another error number means unknown items are not reported as -1728.)
4. By hand, make your own album with exactly the first album's name. `osascript $S/delete_album.applescript '<first album id>'` prints `deleted` without asking anything; your album and the photo are still there. Run it again: `gone`.
5. Rename the second album to `Mine`, then delete it with its id: `renamed`, and it stays. Name it back, move it into a folder, delete again: `deleted` (not `gone`).
6. In System Settings → Privacy & Security → Automation, switch Photos off for the terminal, then repeat step 2: the error ends in `(-1743)`. Switch it back on.
7. Once the app can apply: apply more than 200 rejects, check the count in the album, then undo: both albums are gone, the photo count of the library is unchanged.
