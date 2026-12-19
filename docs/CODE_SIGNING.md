# Windows code signing

Oxide Studio Publisher releases can be signed with an Authenticode certificate. The release
workflow is already wired for signing; public releases stay unsigned until the two repository
secrets below are configured.

The project is licensed under Apache-2.0. Its SignPath Foundation code-signing policy is in the
README; SignPath Foundation signing is being applied for.

## What gets signed

When signing is configured, the `Release` workflow signs and verifies:

- `target/release/oxide-studio-publisher.exe`
- `target/release/oxide-diag.exe`
- `dist/oxide-studio-publisher-<version>-setup.exe`

The embedded Inno Setup uninstaller (`unins000.exe`) is not separately signed by this workflow.
The setup executable and the shipped application binaries are the important signatures for
download, installation, and the in-app updater.

## Certificate choices

Use a certificate with the **Code Signing** extended key usage and an exportable PFX/private key
for the current workflow. For GitHub-hosted runners, a cloud HSM or remote signing service is
usually preferable to a USB-token-only certificate.

Common options:

| Option | Notes |
| --- | --- |
| SignPath Foundation | Free for eligible open-source projects; signing is performed by SignPath with its own identity. Check the current terms: <https://signpath.org/terms.html>. |
| Certum / Sectigo / DigiCert OV | Paid organization-validated certificate; seek a cloud-signing/HSM option for CI. |
| EV code-signing certificate | Paid; usually better initial SmartScreen reputation. USB-token EV certificates do not work directly on GitHub-hosted runners. |
| Azure Artifact Signing (formerly Trusted Signing) | Managed Microsoft signing, roughly $10/month if eligible. Eligibility is limited by country and by organization history; check the current requirements before choosing it. |

A self-signed certificate is useful for local testing only and does not remove Windows
“Unknown publisher” warnings for users.

## Repository secrets

Add these under **GitHub → repository Settings → Secrets and variables → Actions**:

- `WINDOWS_CERT_PFX_BASE64`: base64 of the PFX file containing the code-signing certificate and
  private key.
- `WINDOWS_CERT_PASSWORD`: the PFX password.

Create the base64 value locally without committing the certificate:

```powershell
$bytes = [IO.File]::ReadAllBytes("C:\secure\codesign.pfx")
[Convert]::ToBase64String($bytes) | Set-Clipboard
```

Do not commit `.pfx`, `.p12`, or password files. The workflow writes the certificate only to the
ephemeral runner temp directory and removes it after signing.

If only one secret is configured, the signing step fails instead of silently producing an
incorrectly configured release.

## How the release workflow signs

The workflow uses `signtool.exe` from the Windows SDK with SHA-256 file digesting and a trusted
timestamp:

```text
signtool sign /fd SHA256 /f codesign.pfx /p <password> /tr http://timestamp.digicert.com /td SHA256 <file>
```

It runs the signing step for the executables before packaging, then a second signing step for the
final setup executable after Inno Setup finishes. Every signed file is verified with:

```text
signtool verify /pa /v <file>
```

## Manual verification

After obtaining a signed build:

```powershell
Get-AuthenticodeSignature .\target\release\oxide-studio-publisher.exe
Get-AuthenticodeSignature .\dist\oxide-studio-publisher-1.54.0-setup.exe
signtool verify /pa /v .\dist\oxide-studio-publisher-1.54.0-setup.exe
```

The status should be `Valid`. Check that the signer and timestamp are present.

## Cloud HSM signing

If the certificate provider does not expose an exportable PFX, replace the PFX secret step with
the provider’s GitHub Action or CLI (for example, a remote signing service or cloud KMS). Keep the
same order: sign the two executables before packaging, then sign the setup executable after Inno
Setup finishes. The rest of the workflow does not depend on how the signature is produced.

## SmartScreen expectations

Code signing makes the publisher verifiable and removes the generic “Unknown publisher” warning,
but reputation is separate. A new OV certificate may still trigger SmartScreen warnings until
reputation accumulates. EV certificates and managed signing services generally improve initial
reputation, but no certificate guarantees that every user sees no warning immediately.
