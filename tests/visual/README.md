# Visual regression suite

Run with `script/regress.sh` (`--update` re-records goldens). Full guide:
[docs/testing/README.md](../../docs/testing/README.md).

- `scenarios/*.sh` — one short file of steps per scenario (logical px)
- `golden/<scenario>/<theme>-<shot>.png` — expected 2× screenshots (magenta = masked)
- `masks.sh` — named rectangles for volatile regions
- `config/default`, `config/empty`, `config/sessions`, `config/lost` — the app's config dir for a run (theme set per run)
- `fixtures/postgres.sql` — pins the seed's random and time-dependent values
- `fonts.conf` — the only system fonts the app sees during a run
- `results/` — failures of the last run (git-ignored)
