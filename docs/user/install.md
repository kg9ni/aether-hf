# Installing Aether HF

Everything is on the [releases page](https://github.com/KK4ODA/aether-hf/releases). Each
release carries the desktop application for Windows, Linux and macOS, the daemon on its own
for gateways, a `SHA256SUMS` file, and a software bill of materials.

---

## 1. The desktop application

One thing to install and one thing to double-click. It contains the modem daemon
(`aetherd`), the station panel, and a window around them.

### Windows

Download `aether-hf_<version>_x64-setup.exe` and run it. It installs for the current user
under `%LOCALAPPDATA%\Aether HF\` and needs no administrator rights.

**About the SmartScreen warning.** The installer is not yet signed with a Windows code-signing
certificate, so Windows will say "Windows protected your PC" the first time. Click *More
info*, then *Run anyway*. What you *can* check: the `SHA256SUMS` file on the release page
lists the installer's hash —

```powershell
Get-FileHash .\aether-hf_<version>_x64-setup.exe
```

— and updates installed by the application itself are verified against an Ed25519 signature
that is built into it, so a download host cannot hand it something else. Certificate signing
through an open-source signing service is on the roadmap (`docs/ROADMAP.md` §9).

First run writes a configuration with a placeholder callsign and no keying, so nothing
transmits until you have been through **Setup** — which is where the panel opens until the
first save: callsign and the rules you operate under, radio interface and devices, receive
level, save. Aether judges every transmission against those rules before it keys the radio, and
transmits nothing until you have said which rules apply, how the station is controlled (local,
remote or automatic) and your license class — an update from an earlier version asks for them
too, in a banner on every tab (`docs/user/fcc-regulatory-controls.md`). The configuration lives at
`%APPDATA%\aether-hf\station.toml`; the daemon's output for this run is `aetherd.log`
beside it and the run before it is `aetherd.prev.log`, and *Help > Open the configuration
folder* takes you there. If restarting the modem made a problem go away, the log worth
reading is `aetherd.prev.log` — the one from the run that misbehaved. Every run of the last
30 days is also kept in the `logs` folder beside it (the last ten at least, whatever their
age), each named for when it began (in UTC, like `aetherd-20260927-011200.log`), so a problem
from a few weeks ago can still be looked up.

**VarAC.** If VarAC is on this computer, a banner offers to set it up for Aether: **Set up**
writes a VarAC profile, *VarAC_Aether*, and an Aether profile, *VarAC default*. Do Setup first,
then see the manual's [VarAC in one step](../manual/manual.md#varac-in-one-step).

**A change in Setup takes effect when you save it.** Until then the modem runs on what it had,
and the panel says so: the Setup tab carries an amber dot, the step you changed is marked, the
save bar at the foot of the tab names what is not saved, and every other tab shows a banner with
*Review in Setup* and *Discard changes*. Most settings apply the moment they are saved; a sound
card, any radio control setting, External programs, compression, the update channel or the callsign
restarts the modem, which takes a few seconds.

**A sound card unplugged, or in another USB port.** Aether keeps running without it, says so in
a banner, transmits nothing, and opens it again by itself when it comes back: no restart. A
radio interface plugged into another USB port is a new device to Windows, which names it again
with a number (`Speakers (USB Audio CODEC)` becomes `Speakers (2- USB Audio CODEC)`). Aether
finds it under that name when there is exactly one such device, uses it, and shows a banner
with **Keep** to save the new name in Setup; with two of the same model plugged in it does not
guess, and Setup step 2 names the one to use. Windows gives the new device its own settings: in
*Settings › System › Sound*, open it and set its format to *48000 Hz*, its input level as
before, and turn off *Audio enhancements* and, under *Advanced*, *Allow applications to take
exclusive control*. Aether opens it again within a few seconds of the change.

**Keying, and the dial.** Setup step 2's *Radio control* keys the radio through a serial line
(RTS or DTR), the radio's own *CAT command*, a CM108-class interface's GPIO pin, `rigctld` or
FLRig; or it leaves the radio to the *External program* (VarAC or Winlink Express keys and tunes the
radio, see [host-programs.md](host-programs.md)), or to *None* for a VOX interface. Its *Dial*
line says what reads the dial and tunes the radio with the choice made. Its *Preset*
list fills the fields in for a known interface (an Icom with USB audio, a Yaesu, a
SignaLink, a DRA or URI board) once, when you pick it; the fields are what the modem uses, and
changing one by hand shows *Manual*. Only CAT, `rigctld`
and FLRig also read the dial, which the rules are judged at; with any other keying you say
where the dial is on the Session tab, and again after every change of frequency. An **Icom
with USB audio** (IC-7300, IC-7610, IC-9700, IC-705) needs nothing but its USB cable: choose
the rig's COM port, *CAT command* and *Icom CI-V*, and in the rig's menu (*MENU › SET ›
Connectors › CI-V*) set *CI-V USB Port* to *Unlink from [REMOTE]* and *CI-V USB Baud Rate* to
the rate in Aether (19200 unless you already use another, such as 38400); the CI-V address is the rig's (IC-7300 94, IC-7610 98, IC-9700
A2, IC-705 A4). Only one program can hold the port: close a logger or rig-control program
that has it, or share the radio through `rigctld`. A **Kenwood** on *CAT command* is asked what
it is: a TS-480, TS-590S, TS-590SG, TS-890S or TS-990S is keyed with DATA SEND (`TX1;`) and
transmits its data input, ACC2, the DATA connector or USB, as its menu sets; any other radio
(an Elecraft, a TS-2000, one that has not answered) with plain `TX;`, which on most Kenwoods
transmits the microphone. Help › About's *Radio control* says which radio answered and the
command; `source = "mic"` under `[ptt]` keys a Kenwood's microphone instead. With CAT, the
port's RTS and DTR lines stay off, so an interface that keys from one of them on the same port
(a Digirig) does not key the radio. When CAT works, the dial appears in the
header; when it does not, a banner names the port and what the radio answered. Over CAT,
`rigctld` or FLRig, Aether asks the radio after every release whether it left transmit, and
sends the release again if it has not: a radio still transmitting after three releases shows
in the Fault banner and gets the release every 2 s until it receives. RF in the CAT cable is
the usual cause, so turn the power down for data and put ferrites on the cables. A Kenwood or a
Yaesu on CAT also says its power setting, and a banner says when it is above *Power* in Setup
step 1.

**The radio's mode.** With CAT, `rigctld` or FLRig, Aether reads the radio's mode every five
seconds while it is idle and transmits nothing while the radio is in a mode that does not send
the modem's audio on your sideband: LSB after a phone contact, CW, AM, FM or RTTY. Setup step 2's
*Radio mode* says what it does then: *Data mode* (the default) sets the radio's data mode on the
sideband (DATA-U on a Yaesu, USB-D on an Icom, PKTUSB through `rigctld`; USB on a Kenwood or a
radio without one), *USB* sets plain USB, and *Check only* changes nothing. A radio already in USB
or its data mode is left as it is. A banner on every tab says when the radio is off its sideband.
With a serial line, VOX or an external program keying the radio, Aether cannot read its mode:
check it yourself before leaving a station unattended.

**Closing the window stops the modem.** When that would interrupt something — a session,
a Test session, a call, a probe, a transmission — the application asks first and names
it; *Keep running* leaves everything as it was. If you close anyway, the modem ends a
session on the air before it stops (a disconnect, the other station's answer, and each
station's callsign in Morse when it identifies), which can take about 20 seconds after the
window has gone. A
daemon the application did not start (a gateway service) runs on, and closing asks
nothing.

**Uninstalling** (*Settings › Apps*, or *Uninstall Aether HF* from the Start menu) removes
the program. What you made is yours, and it stays unless you say otherwise. The uninstaller
asks first about settings and caches: answering No (or pressing Enter) keeps everything and
asks nothing more. Answering Yes goes on to the next question, and so on:

| Asked | What it is | Where |
|---|---|---|
| Settings and caches | `station.toml` and its backups, the dial memories; the installers kept for going back; the window's stored data (the text sent, the waterfall's controls) | `%APPDATA%\aether-hf\`, `%LOCALAPPDATA%\aether-hf\`, `%LOCALAPPDATA%\org.aetherhf.desktop\` |
| Profiles, logs and history | the profiles, `aetherd.log` and the one before it, the stations heard, the session history | `%APPDATA%\aether-hf\` |
| Recordings | the audio and sidecars of your recorded and Test sessions — asked with a warning of its own, and only after the other two | `%APPDATA%\aether-hf\recordings\` |

The dated daemon logs (`logs\`) and the zips written by *Send files…* (`shared\`), both in
`%APPDATA%\aether-hf\`, are kept whatever you answer; delete them by hand if you want them gone.

A recordings folder you moved elsewhere (`[record] dir`) is never touched, and neither is
anything you put in these folders yourself. An update, and a silent or passive uninstall,
keep everything without asking. The uninstaller's own *Delete the application data* box
removes only the window's stored data.

### Linux

A Debian package, `aether-hf_<version>_amd64.deb`, for Debian 12 / Ubuntu 22.04 and later:

```bash
sudo apt install ./aether-hf_<version>_amd64.deb
```

or an AppImage, `aether-hf_<version>_amd64.AppImage`, which runs from wherever you put it
(`chmod +x` it first). Both need ALSA; the package declares it. The configuration is
`~/.config/aether-hf/station.toml`.

### macOS

`aether-hf_<version>_aarch64.dmg` runs on Apple Silicon (any Mac from 2020 on, macOS 11 or
later). Open it and drag *Aether HF* into *Applications*.

**It is not signed by Apple.** Signing and notarizing a Mac application needs an Apple
Developer account, which this project does not have yet. The app carries an ad-hoc signature, so
the first time you open it macOS says Apple could not verify it. Close that message, open *System
Settings*, *Privacy & Security*, and click *Open Anyway* on Aether HF's line under *Security*.
Click *Open Anyway* again when macOS asks, and give your Mac's password. After that it opens
normally.

The first time Aether opens the radio's sound card, macOS asks whether Aether HF may use the
microphone: click *Allow*. macOS counts every sound card as a microphone, and without it Aether
hears nothing. If you refused, turn *Aether HF* on in *System Settings*, *Privacy & Security*,
*Microphone*, then quit Aether and open it again.

Aether HF 0.2.0-beta.193 and earlier, and the nightly builds of 2026-12-06 and earlier, carried
no signature at all. macOS says they are damaged and should be moved to the Trash, and *Privacy &
Security* offers no *Open Anyway*. Clear the download flag once, in Terminal:

```bash
xattr -dr com.apple.quarantine "/Applications/Aether HF.app"
```

and open it normally after that. As on Windows, `SHA256SUMS` on the release page lets you
check the download (`shasum -a 256 aether-hf_<version>_aarch64.dmg`). The configuration is
`~/.config/aether-hf/station.toml`; the modem's audio goes through Core Audio, keying
through a serial line, CAT, a CM108-class interface's GPIO pin, `rigctld` or FLRig as on the other
systems. Nobody has run this build on a Mac
with a radio yet — a report, good or bad, is worth an issue.

### Updating

The application looks for a newer version when it starts and asks before installing one.
Which releases it offers is a setting — **Setup → Updates**: *stable releases only*, *betas
too*, or *nightlies too*. Unset, it follows the installation: a beta follows the betas and a
stable release the stable releases. (Beta 56 moved a beta installation still set to stable
to *betas too*: every release so far has been a beta, and the panel had written *stable*
into nearly every configuration whether or not anybody chose it. Choosing stable again is
kept; the updates window then says there is no stable release yet.) A stable installation
is never offered a beta or a nightly. *Help > Check for updates…*, or *Check for Updates* on
the panel's Help / About tab, asks now, on whatever the setting says at that moment.

**Update required.** Two stations connect only when they run the same *link protocol*,
the rules their modems speak on the air. Most releases keep it. A release that changes it
says so: its notes open with *Update required*, and the updates window titles the offer the
same way. Beta 85 is link protocol 7 and does not connect to beta 84 or earlier. Update
before your next contact, and ask the stations you work with to do the same. A call from, or
an answer to, a station on another protocol is not taken as a contact: the panel says which
of the two needs to update.

**If Aether HF is still running.** On Windows the installer and the uninstaller wait for
it first. After an update started from the application, they wait up to 20 seconds for it
to finish closing. If it is still open, they close it, and ask first when you run them
yourself. It ends a session and releases the radio before it closes. The modem itself is
never stopped by force: it is asked to stop. If something else still holds a file, such as
an antivirus or a copy started as administrator, the old file is renamed to
`aether-hf.exe.old` (or `aetherd.exe.old`) and the new one is installed beside it. Aether HF
deletes the old one the next time it starts. The installer's details name the program that
held the file. Versions up to beta 113 stopped instead with *Failed to kill Aether HF*. To
install over one of those by hand, choose *Do not uninstall* on the installer's first page,
or update from the application.

Every version the application installs is kept on the machine (`%LOCALAPPDATA%\aether-hf\rollback\`
on Windows, `~/.local/state/aether-hf/rollback/` on Linux and macOS), so if an update does not work
for you, *Help > Restore the previous version…* goes back without a network. That works on
Windows and with the Linux AppImage; it has not been made to work for a `.deb` install or on
macOS, where you reinstall the older release from the releases page instead. When a
version changes the shape of the configuration file, it backs up the old file beside itself
first (`station.toml.bak-v4`, named after the shape it was in). An older version cannot read
a newer shape, so going back across such a change puts that copy back: from beta 57 a restore
does it before installing, keeping your settings as they are now as
`station.toml.newer-v5`, and a daemon that finds a newer file starts from the newest copy it
can read and says so on the panel. Otherwise your settings are not touched by an update or a
restore.

### Profiles

Everything on the Setup tab, the transmit level and the waterfall's controls are saved
under a **profile**, chosen at the top of Setup. Your settings became the profile
*Default* the first time this version started; **Save as…** keeps the current settings
under another name (a second radio, the truck, a portable setup) and switching profiles
changes the station to it — a sound card, port or callsign change restarts the modem, as
a save does. A `*` after the name means the running settings have changed since the
profile was last saved; **Save** writes them to it, and switching with unsaved changes
asks first.

A profile is a file — `profiles\<name>.aetherprofile` beside the configuration, JSON —
so **Export…** saves a copy to keep or carry, and **Import…** on another computer brings
it in. What is this computer's own (the panel's port, the log file, the recordings
folder, the update channel, debug mode, the KISS port's address) is never in the file; a device the other computer does not have is shown as
*not on this computer* in the device lists, with the port that has the same interface
behind it named when there is one, and the modem stays receive-only until you choose.
A profile written by an older version loads with defaults for what it does not have; one
written by a newer version says so rather than loading half of itself. **More** holds the
rest: a new profile from the defaults or from a preset, rename, duplicate. Aether comes
with presets for Winlink Express P2P (2300 and 500 Hz), an RMS Trimode gateway, VarAC and
RadioPost (P2P, a gateway, a gateway sharing the radio through rigctld). A profile made
from one is your station as it is, with only that program's settings changed: the ports it
uses, who keys the radio, the bandwidth and the control. The **×** beside a profile in the
list deletes it once you confirm; the one in use, and the last one, cannot be deleted.

---

## 2. The daemon on its own

For a gateway, or a station run from a terminal. `aetherd-<version>-<target>.tar.gz` (Linux
x86_64 and aarch64 — a Raspberry Pi 4 or 5 on Raspberry Pi OS 12 or later — and macOS on
Apple Silicon) or `.zip` (Windows) holds the binary, the station panel it serves, the systemd unit and the gateway
documentation. `docs/user/gateway-kit.md` is the rest of the story.

```bash
tar xzf aetherd-<version>-aarch64-unknown-linux-gnu.tar.gz
cd aetherd-<version>-aarch64-unknown-linux-gnu
./aetherd --example-config > station.toml     # then edit it
./aetherd --config station.toml
```

---

## 3. Checking a download

```bash
sha256sum -c SHA256SUMS --ignore-missing
```

The `.spdx.json` file on each release lists every component the release was built from and
its licence. Every installer and gateway tarball also carries the licence texts themselves,
Aether's and every component's, in `ui/docs/` beside the operator's manual (the Help tab's
**About**, **License**).

---

## 4. Building from source

`app/README.md` for the desktop application, `docs/user/gateway-kit.md` §2 for the daemon.
