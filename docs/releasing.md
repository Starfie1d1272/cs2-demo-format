# Releasing CS2 Demo Format

The npm package and the three native CLI archives share one version and one source commit. Wait for the exact release commit's **CI on main**: TypeScript (including both packed npm consumer checks), Rust lint and tests, and the macOS, Windows and Linux release-binary smoke tests must all have run successfully. A green run with skipped jobs doesn't qualify. Version changes already trigger both tracks. If the final release commit updates only the notes, run **CI → Run workflow** on `main` before tagging; this runs the full matrix on that exact commit.

After qualification, push the new `vX.Y.Z` tag for that commit. The npm and GitHub releases can proceed in parallel, but both download the artifacts from the same successful run without rebuilding. GitHub Actions verifies the download digests. The GitHub Release also carries `SHA256SUMS.txt` for the three exact archives. Version tags can be created but not moved or deleted.

If npm delivery fails after qualification, rerun **Publish npm** on the same tag. If the Actions archive has expired or the newest exact run is incomplete, publishing stops instead of rebuilding an unchecked artifact. To recover while that commit is still the head of `main`, re-run full CI on `main` first. Otherwise cut the next version from a newly qualified `main`; don't move an old tag.
