# Frontend

Sources of everything in `public/`, which the server serves as it stands.
Run `bin/build-assets` after changing anything here, or a template's CSS
classes, and commit `public/` with the change. CI runs `bin/build-assets --check`.

- `static/`: copied unchanged (error pages, which are also compiled into the
  program, icons, `robots.txt`).
- `stylesheets/`: `application.css`, and `tailwind.css`, which Tailwind CSS
  builds from the classes used in the templates, the Rust source and
  `javascript/`.
- `javascript/`: the application's own modules and Stimulus controllers. A new
  controller also needs a line in `IMPORTMAP` (`crates/app/src/html.rs`).
- `vendor/`: Turbo and Stimulus, as shipped in turbo-rails 2.0.23 and
  stimulus-rails 1.3.4 (MIT, licences beside them).

Files in `public/assets` carry the first 8 digits of a SHA-1 of their content
in their names, and browsers keep them forever. The names follow the rule of
Propshaft, which built them before, so unchanged files kept their names.
