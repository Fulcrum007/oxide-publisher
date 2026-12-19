# Repository instructions

## Feature-change documentation sync

For every feature or user-visible behavior change:

1. Update `README.md` (feature description, known limitations, release history).
2. Update the **About** dialog and **Help Center** text in `src/ui_update.rs` so the in-app documentation matches the feature.
3. Add or update the `CHANGELOG.md` entry.
4. Update version strings and release artifacts when the change is shipped.

Do not ship a feature while its README, About, or Help text still describes the old behavior.
