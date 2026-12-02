# 60-second demo

A script for a showcase video. It uses only generated test pictures (25 of them: 5 groups, 15 suggested
rejects). Nothing of yours is read.

## Before recording

From the repository folder (prerequisites as in the [README](../README.md)):

```sh
(cd app && npm ci && npm run build && cargo build --release)
DEMO="$(mktemp -d /tmp/bursthunter-demo.XXXXXX)"
cargo run --manifest-path engine/Cargo.toml --example make_fixtures -- "$DEMO/Weekend"
echo "$DEMO/Weekend"    # copy this path: you paste it in the video
cd app
HOME=/Users/you BURSTHUNTER_DATA_DIR="$DEMO/data" BURSTHUNTER_PHOTOS_AUTOMATION=false ./target/release/app
```

The last line starts the app with a new, empty data folder next to the pictures, so none of your libraries
appear. `HOME=/Users/you` keeps your user name out of the suggested Apple Photos path, and Photos automation is
off.

Open <http://127.0.0.1:8000> in a private browser window about 1200 pixels wide. (Port taken? Add
`--port 9000` to the last command.) Rehearse once, then make a new `DEMO` folder for the real take.

## The script

| Time | Do | Say |
|---|---|---|
| 0:00 | Show the empty Home page. | "I take ten shots to get one good one. BurstHunter finds the good one, on my own computer." |
| 0:07 | Paste the path under **Folder**, press **Add Folder**. | "Point it at a folder." |
| 0:11 | Press **Scan**. | "It reads every shot, and changes nothing." |
| 0:15 | Point at the numbers, press **Review 5 groups**. | "25 photos, 5 groups, 15 it would set aside." |
| 0:20 | Point at the outlined **Best** shot and the scores. | "Each burst comes with the sharpest, best-exposed shot picked." |
| 0:26 | Press `1`, then `3`. | "Disagree? One key picks another. And back." |
| 0:31 | Press `Enter`, then `k`, then `x`. | "Next group. Keep them all, or only the best." |
| 0:37 | Open a photo with its arrows button, press `Esc`. | "Look closer any time." |
| 0:41 | Press **Apply 15 rejects…**, then **Move to review folder**. | "Apply moves the rest into a review folder. Nothing is deleted." |
| 0:48 | Press **Back to libraries**. Point at the result. | "15 photos moved." |
| 0:52 | Press **Undo last apply…**, then **Put them back**. | "Changed your mind? Everything goes back." |
| 0:57 | Hold on Home. | "BurstHunter. Free, local, written in Rust." |

## Afterwards

Stop the app with Ctrl+C, then remove the demo files (same terminal):

```sh
rm -r "$DEMO"
```
