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
