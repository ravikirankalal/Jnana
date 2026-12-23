# Download tracking

Run `script/downloads.sh` for today's numbers (`--csv` for a dated row per
version). It only reads; it needs `gh` and `jq`.

## Where a download starts

| Place | What it fetches | Counted |
|---|---|---|
| README badges and "Download manually" | releases page, then a zip | zip |
| Product page "Download" buttons | `/releases/latest`, which redirects to the releases list because every release is a pre-release | zip |
| Install command (README, product page, release notes) | zip and `.zip.sha256` | both |
| In-app updater (from alpha.18) | `.update`, `.update.sig`, zip (no `.sha256`) | all three |
| Build from source | a clone | clones only |

GitHub keeps one running total per release file. It gives no date, country or
referrer for a download. The product page (GitHub Pages) has no visit
statistics. Repository traffic covers 14 days and only the github.com pages,
and raw file fetches of the install script are not reported.

## Reading the numbers

- `manifest` approximates in-app update attempts.
- `sha256` approximates install script runs, both first installs and re-runs
  to update.
- `other~` (zip minus the two) approximates browser or manual downloads.

These are estimates. Anyone can fetch any file by hand, a failed or repeated
download still counts, and the three kinds can't be matched to each other.

What can't be known: how many people, how many are new, whether they ever ran
the app, or which downloads are ours. Our own installs, QA and CI are
included; for example, the macOS update test downloaded the published
alpha.18 files on 2026-12-22.

Replacing or deleting a release file resets its count, so don't re-upload
assets.

## Keeping history (not set up; needs approval)

The totals are cumulative, but only snapshots show when downloads happened,
and traffic older than 14 days is lost.

| Option | Effort | Trade-off |
|---|---|---|
| A. Run the script by hand weekly, save the CSV | none | gets forgotten |
| B. A weekly Claude scheduled task appends the CSV and traffic to a private Google Sheet (recommended) | small | needs approval and Drive and repo access in that session |
| C. A weekly GitHub Actions job | small | automatic workflows are stopped; traffic needs a personal token secret |
| D. A second, website-only zip name, so browser downloads are counted apart | release workflow and page change at every release | only worth it once there are outside users |
| E. Page analytics (for example GoatCounter) | small | third party on the site; counts clicks, not downloads |
