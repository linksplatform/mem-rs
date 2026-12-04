---
bump: patch
---

### Security
- Refresh the library and persistence example lockfiles to patched dependency versions and remove the unused, unmaintained `paste` test dependency.
- Require dependency audits, including informational advisories and yanked versions, before package builds and releases, and verify the committed dependency graph in CI.
