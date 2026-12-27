# Package manager releases

All three managers install the CLI with both names, `ripbi` and `rib`.
The desktop app has its own installer. A release supplies the Windows x64
ZIP to WinGet and Scoop. Homebrew uses the existing Apple silicon and Linux
x64 and arm64 archives. None of the managers runs an install script from
the repository.

## Review a candidate

The **Package managers** workflow downloads the 0.18.2 release, verifies
the four archives and uploads a `package-manifests` artifact. It installs
the generated manifests on disposable Windows, Linux and macOS runners.
The Windows jobs test a **local** WinGet manifest and a Scoop JSON file.
They do not require a published listing. To reproduce the generation step
locally with Python 3.11+ and the GitHub CLI, start at the repository root.

```sh
gh release download v0.18.2 --repo bgarcevic/ripbi --dir dist \
  --pattern sha256sums.txt --pattern 'ripbi-0.18.2-*'
python3 scripts/package_managers.py v0.18.2
python3 -m unittest discover -s scripts -p 'test_package_managers.py'
```

The generator rejects missing or duplicate checksums, changed archives,
unexpected layouts and missing command names. It reads release bytes locally.
Inspect the result in `target/packages`. The generated WinGet directory is
ready to pass to `winget validate`. For a test with local manifests enabled
on a disposable Windows VM, try each installation method on a fresh machine.

```powershell
$manifest = 'target\packages\manifests\b\bgarcevic\ripbi\0.18.2'
winget validate $manifest
winget install --manifest $manifest --scope user
```

```powershell
scoop install .\target\packages\bucket\ripbi.json
```

For the formula, use a temporary Git repository as in the
[Homebrew CI job](../.github/workflows/package-managers.yml). Run
`brew test bgarcevic/ripbi/ripbi`. On all platforms check both `ripbi --version`
and `rib --version` from a new terminal. After the first release containing
the updated CLI, run `ripbi update --check`. It should return 0 and print
the command for the manager owning the executable. Older releases, including
the smoke-test archive, predate that protection.

## Enable publication after review

The [tag workflow](../.github/workflows/release.yml) generates fresh manifests
from the actual version, filenames and SHA-256 sums before creating each
release. It includes `ripbi.json` as a standalone Scoop download and stores
the full tree as a workflow artifact. The two optional jobs below have
independent gates. Publishing uses only the generated artifact from the
same run. Configure both environments to accept release tags only.

1. For the [Scoop bucket](https://github.com/ScoopInstaller/Scoop/wiki/Buckets)
   and [Homebrew tap](https://docs.brew.sh/How-to-Create-and-Maintain-a-Tap),
   create the public repository `bgarcevic/homebrew-ripbi` with an initialized
   `main` branch. Add a dedicated write deploy key on that repository. Store
   its private half as `RIPBI_PACKAGE_DEPLOY_KEY` in the `package-managers`
   environment of this repository, then set the repository variable
   `RIPBI_PUBLISH_TAP=true`. The release job advances `bucket/ripbi.json` and
   `Formula/ripbi.rb` together. A rerun skips an unchanged or newer version.
2. For [WinGet submission](https://learn.microsoft.com/en-us/windows/package-manager/package/repository),
   confirm `bgarcevic.ripbi` as the identifier and prepare a GitHub account
   authorized to fork and submit to `microsoft/winget-pkgs`. Store its
   [WinGetCreate token](https://github.com/microsoft/winget-create/blob/main/doc/token.md)
   as `RIPBI_WINGET_TOKEN` in the `winget` environment. Set the repository
   variable `RIPBI_SUBMIT_WINGET=true`. The job checks the pinned tool's
   SHA-256 before supplying the token through its environment and
   [opening a PR](https://github.com/microsoft/winget-create/blob/main/doc/submit.md)
   for each new version. Microsoft validates the package independently.
   Check for an existing submission before retrying a failed upload.

After the first successful publication, run the commands in the
[installation guide](../book/manual/installation.md) on clean machines,
including `winget install ripbi` via the public index and `scoop install ripbi`
after adding the bucket. Update the preview notice for each verified channel.
