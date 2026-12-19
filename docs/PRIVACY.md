# Privacy policy

**Effective date:** 2026-12-19  
**Application:** Oxide Studio Publisher Pro  
**Maintainer:** Dan Borja

## Summary

Oxide Studio Publisher is an offline-first desktop application. It does not require an account,
does not include analytics or telemetry, and does not upload documents, images, fonts, settings, or
project files.

## Data stored on your PC

The application stores its working data locally:

- project files you create or open, including images embedded in `.oxpub` files;
- application settings (including UI scale, recent files, window position, and update preferences);
- local font cache and autosave/recovery files;
- an optional local crash log if the application encounters an error;
- temporary update-download files when you choose to download an update.

These files are not transmitted by the application. If you enable Windows crash reporting, Windows
itself may handle crash information independently of this application.

## Network access

The application makes a network request only for update checking:

- It contacts `api.github.com` to read the public release metadata for
  `Fulcrum007/oxide-publisher`.
- If you choose **Download Installer**, it contacts `github.com` to download the release installer.
- The application does not send your documents, images, settings, or project files as part of
  these requests.

Update checking is off at startup by default. It runs when you use **Check for Updates...** or
when you enable **Check for updates on startup** in the About dialog. GitHub receives normal
network request information such as your IP address and user agent; GitHub's own privacy
statement applies to its services:
<https://docs.github.com/site-policy/privacy-policies/github-general-privacy-statement>.

## Third-party components and services

The application uses open-source libraries and local Windows APIs. It does not include advertising,
analytics, or cloud-sync services. Windows Spell Checking and DirectML are operating-system
services and are governed by Microsoft's terms and privacy policies.

## Updates and deletion

Uninstalling the application removes the installed program files. Project files and application
data you created remain on your PC unless you delete them. To remove local application settings
and caches, delete the application's local app-data folder after uninstalling.

## Changes

Changes to this policy will be recorded in the repository history and, when material, in the
application changelog.

## Contact

Questions about privacy can be sent to Dan Borja at
<dan.borja.jr@gmail.com>.
