# Releasing

A tag such as `v0.2.0` makes GitHub build, sign and publish that version for Macs with Apple silicon, and offer it with
Homebrew: `.github/workflows/release.yml`.

## Once

Only the user can do this. macOS refuses downloaded apps without it.

1. Join the [Apple Developer Program](https://developer.apple.com/programs/enroll/). It costs about $99 a year.
2. In Xcode, Settings, Apple Accounts, Manage Certificates: add a **Developer ID Application** certificate.
3. In Keychain Access, under My Certificates, export it as a `.p12` file with a password.
4. In [App Store Connect](https://appstoreconnect.apple.com/access/integrations/api), Users and Access, Integrations: make a
   team key with the role Developer. Download its `.p8` file, which works only once, and note the key's id and the issuer id.
5. On GitHub, in the repository's Settings, Secrets and variables, Actions, add these secrets:

| Secret | Value |
| --- | --- |
| `APPLE_CERTIFICATE` | what `base64 -i certificate.p12 \| pbcopy` copies |
| `APPLE_CERTIFICATE_PASSWORD` | the password from step 3 |
| `APPLE_NOTARY_KEY` | the text in the `.p8` file |
| `APPLE_NOTARY_KEY_ID` | the key's id |
| `APPLE_NOTARY_ISSUER` | the issuer id |

Keep both files somewhere safe, outside of the repository.

## Each version

1. Set `version` in `Cargo.toml` and run the checks in `AGENTS.md`, which also bring `Cargo.lock` up to date.
2. Try the package: `scripts/release.sh --trial` builds the `.dmg` without a certificate.
3. Commit, then `git tag v0.2.0` and `git push origin main v0.2.0`.
4. Once the workflow is done, `git pull`: it has put the new version into `Casks/sidestack.rb`.

If it fails before "Publish", fix the cause and move the tag. After that, use a new version: people may have the old one.

To build a signed version here, set what `scripts/release.sh` names at its top and run it without `--trial`.
