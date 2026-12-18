# Notes for agents working on Flick

## The owner's Mac app

- The owner's Flick is installed in `/Applications/Flick.app`, the copy Finder,
  Spotlight and Launchpad list. It updates itself from GitHub Releases.
- Dev builds run from the build folder: `desktop/app/build.noindex/Flick.app`
  (`cd desktop/app && FLICK_LOCAL_SIGN=1 scripts/bundle.sh`) and
  `desktop/build.noindex/release-mac/` (`scripts/release-mac.sh`). Never copy,
  move or install a build over `/Applications/Flick.app` unless the owner asks.
  If a test needs his copy to quit, start it again right after.
- Build output goes only into folders whose names end in `.noindex`, so
  Spotlight never lists a dev build next to the installed app. A new script
  that writes a `.app` must do the same (or pass `FLICK_BUILD_OUT` with a
  `.noindex` folder).
- A Flick opened outside `/Applications` and `~/Applications` moves itself
  into `/Applications` on launch (`FlickCore/Install.swift`). Builds under
  `desktop/app/build*/`, `build*/release-mac/` and `.build/` never move;
  set `FLICK_NO_MOVE=1` to keep any other test copy where it is, or
  `FLICK_INSTALL_DIR=<folder>` to point the move at a throwaway folder.

## Flick works in any app

- No app-specific code or prompt text: no bundle ids, app names, menu paths or
  recipes for one program. The planner already knows well-known programs; what
  it needs is a good picture, a good element list and the result of its steps.
- Where code has to know what kind of app it faces, ask the system (browsers
  are the apps registered to open https links, `Browsers.swift`) or look at
  what the app carries (Chromium's files, `SecureFieldMask.swift`).
- A safety check may keep a list of known apps. An app that is not on it gets
  the careful behaviour, never the loose one.
- Shortcuts that skip the model stay only as long as they are general.
- Judge a change on apps Flick has never named: see `docs/any-app.md`.
