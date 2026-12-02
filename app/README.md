# BurstHunter app

The web app: Laravel for Rust with an Inertia, React and Tailwind frontend. It runs on `127.0.0.1` only and loads
nothing from the internet. Image work lives in the `../engine` crate.

First run, from this folder:

```sh
../scripts/node-env.sh npm ci
../scripts/node-env.sh npm run build
~/.laravel/bin/laravel key:generate
~/.laravel/bin/laravel migrate
cargo run
```

Then open http://127.0.0.1:8000.

Checks: `bash ../scripts/verify.sh`. Conventions: `AGENTS.md`. Choices made: `../docs/DECISIONS.md`.
