# Sending to a machine

The toolbar's **Send** button (and File › Send to Machine…) shows for a
document whose machine ZigZag sends to. A machine's **link** in Settings ›
Machines says how:

- **Bluetooth (Brother Skitch):** the Skitch window below, which follows
  the whole job.
- **Wi-Fi and USB cable (Brother, Baby Lock Wireless LAN):** Brother and
  Baby Lock home machines with Wireless LAN (the SE700, SE2000, PE900,
  Luminaire, Stellaire, Innov-is and others that Brother's Design Database
  Transfer sends to), over the network or on their USB cable.
- **USB cable (Brother, Baby Lock):** a Brother or Baby Lock machine plugged
  into the computer by its USB cable, where it shows up as a drive (the
  PE545/SE600 class, NQ1700E, PR machines).

Give a machine of your own one of these links to send to it the same way.
Other makers' machines connect by USB only through their own programs, so
they take a file: Export it to a USB stick.

Both go through the **Send to Machine** window: the design with its
picture, where to send it (the machines found on the network and those
plugged in by USB, each with its icon: green and "Connected" when
picked, the outline traced in green while connecting, yellow when there's
nothing), the threads to have ready, and Send Design. A machine on Wi-Fi
also shows in the status bar.

## Sending designs from Browse

With a Wi-Fi or USB cable machine chosen, select one or more saved designs
in **File › Browse… › This Computer**. Choose **Send to Device…** below
the gallery or from the right-click menu. The usual **Send to Machine**
window opens with the selected files at the top. Click **Send** beside
the machine once for the whole selection. The window shows up to four
rows and follows the active file until you scroll the list yourself.
The blue **Sending** button shows the current file or group and the total.
Each active row has a bar showing transfer stages. A green message
confirms that all designs arrived. Closing the window returns you to
the same selection. For unsaved edits, use the toolbar’s **Send**.

A saved design must fit one of the hoops configured for the selected
machine and its reported sewing field, if available. The open document’s
hoop has no effect. Conversions use the machine’s stitch settings.
Matching machine files keep their original bytes after the fit check. Each row shows the name on the machine or why that
file couldn’t be sent. To stop, click the blue **Sending** button
(it shows **Stop** on hover). ZigZag finishes writes already underway
and skips the remaining files. Use **Eject** before unplugging a USB cable.
For a USB stick, use **Export**.

ZigZag writes up to four designs together on recognized USB machine
drives with multi-design storage. Wi-Fi uploads and unrecognized models
go one at a time in the order shown, with no extra clicks. The USB
model comes from the device itself. A generic name uses the one-at-a-time
queue. Grouped writes have been tested on simulated drives.

The USB model list is based on the removable disk sections of Brother’s
[SE-400 instructions](https://support.brother.com/g/b/faqend.aspx?c=us&faqid=faqh00000377_001&lang=en&prod=hf_se400eus)
and the manuals for the [PR650](https://download.brother.com/welcome/doch000601/pr650ug03en.pdf#page=192),
[PR670E](https://download.brother.com/welcome/doch101051/pr670e_om02en.pdf#page=138),
[PR1000E](https://download.brother.com/welcome/doch000751/pr1000e_ug01en.pdf#page=172),
[PR1050X](https://download.brother.com/welcome/doch100781/pr1050x_om01a_en.pdf#page=163)
and [VE2200, Innov-is V3 and BP2100](https://download.brother.com/welcome/doch000972/ve2200v3bp2100ug01en.pdf#page=111).
These describe storage for multiple designs. The limit of four concurrent
writes is ZigZag’s own choice.

The **Brother Innov-is NV880E** profile offers PES over Wi-Fi and frames
of 160 × 260, 150 × 150 and 100 × 100 mm. The default is the largest frame.
Transfer to this model has yet to be tested on hardware.

## USB cable

A machine plugged in by its USB cable is listed by its name as a drive
(looked for again every few seconds, so plugging it in is enough; a USB
stick isn't listed: that's Export's). It's told from a stick by the maker
its device reports (Brother, Baby Lock), which **hasn't yet been tried with
a real machine plugged in**. Send Design writes the design at the top of
the drive, in the machine's format, named after the design (`badge.pes`,
then `badge-2.pes`: nothing is written over), and only says it's sent once
it's there. On the machine, open the designs from the computer and pick
it; they're gone when it turns off, so save one to the machine's memory to
keep it. **Eject** before unplugging the cable. On the command line:
`zigzag usb list` and `zigzag usb send design.svg [--to NAME] [--eject]`.

A BERNINA design on a USB stick is an `.exp` with an `.inf` beside it
holding its thread colors: ZigZag's Export writes both.

## Wi-Fi (Brother and Baby Lock Wireless LAN)

The **Send to Machine** window looks for machines on the computer's
network (a few seconds) and lists each with its sewing field and free
room, by the name set on the machine (Settings › Wireless LAN › Machine
name), as Brother's Design Database Transfer does: there's no address to
type. Join the machine to the same 2.4 GHz network first (Wireless LAN
Enable on, then its Wireless LAN Setup Wizard); if it isn't found, wake it
by touching its screen and click Refresh. A machine the search can't reach
(on another part of the network) can be added by its address under
Advanced Options (the machine shows it under Wireless LAN › Others). On a Mac,
allow ZigZag to find devices on the local network when asked (Privacy &
Security › Local Network).

Send Design checks the design fits the machine's field and memory, sends
it as a PES file (a DST for a machine set to read DST) into the machine's
Wi-Fi pocket: on the machine, press the pocket key, then the Wi-Fi
pocket, pick the design and press Set. The threads to have ready are
listed in sewing order. The machine clears its Wi-Fi pocket when it's
turned off or goes to sleep, so save a design in its memory to keep it.
ZigZag remembers the machine last sent to. Agents use `send_to_machine`
(with `host`, or `drive` for one on its USB cable, when there's more than
one) and `machine_status`.

The protocol is Brother's Design Database Transfer's, reverse-engineered
by others (see NOTICE): HTTPS to the machine with no pairing or password,
through the system's `curl`, which speaks the machine's old TLS. **Not
yet tested from ZigZag on a real machine**; others' clients built from the
same protocol send to an SE700 and an Innov-is BP1530L. Machines from other
makers with Wi-Fi (Janome, Bernina, Husqvarna Viking and Pfaff's mySewnet,
commercial machines on a network) use protocols that aren't public, so
they take an exported file for now.

## Skitch over Bluetooth

The **Skitch window** (the toolbar's Send button or File › Send to Machine…)
runs the whole job, like a slicer's device page follows a print: the design
on the left, what to do on the right, and the steps across the top
(Connect · Home · Send · Trial · Sew · Done).

- **Connect and pair.** It scans for the Skitch. The first time, hold the
  Skitch's Bluetooth button until it beeps, then Connect (or Try Again);
  if the computer asks to pair, accept. On a Mac the Skitch never appears
  in System Settings › Bluetooth (it's a Bluetooth LE device): it pairs
  when ZigZag connects. Allow ZigZag to use Bluetooth if macOS asks
  (Privacy & Security › Bluetooth). Close Artspira first: the Skitch talks
  to one app at a time.
- **Home.** A machine just turned on asks to be homed (frame off, Accept,
  frame back on); the window shows the steps and moves on when it's done.
- **Send:** the hoop with the design where it will sew: **As Placed** (where
  it sits in the studio's hoop, so you can put it high on a cap) or
  **Centered**; the threads to have ready, in sewing order, by Brother
  Embroidery name and number; a "before you sew" checklist; Send Design.
- **Trial run** (Brother's name for it; on by default after sending): press
  Accept on the machine and the needle goes around the design's outline
  without sewing, so you can check it clears the frame's magnets, seams and
  the brim. Trial Again whenever you rehoop.
- **Sew:** Start, then press Start on the machine. The picture shows what's
  sewn, faded where it hasn't been yet, with the needle and the thread on
  now; under it, a timeline of the threads with the needle's place. The
  side shows progress, time left, the thread on now and the next one, and
  at each thread change exactly which thread to put on. The canvas and the
  status bar follow along too.
- **Start / Pause / Stop.** Start (or Resume, or Sew Again) readies the
  machine; Pause is the Skitch's own Start/Stop button (it can't be paused
  over Bluetooth); Stop ends the job, taking the design off the machine.
  While paused, drag along the timeline or step the needle by 1, 10 or 100
  stitches or back to the thread's start, then Resume.
- **Errors** say what they are and what to do (thread breaks, bobbin, needle
  plate, frame). After a thread break the needle goes back over the gap
  (6 stitches for the top thread, 2 for the bobbin, as Artspira does).
- **Minimize** it (–) to keep working while it stitches: the canvas is your
  design again, and the machine's icon at the right of the status bar shows
  what it's doing and how far, with a small bar (click it to bring the
  window back). The window comes back by itself when the machine needs you:
  a thread change, an error, or the end.
- The ••• menu also links to **Brother's Skitch how-to videos** (threading,
  the bobbin, the frame, a thread break, tension, cleaning).
- The window's ••• menu can **connect to a simulated machine**, which does
  each step on the machine by itself, to try it all without a Skitch.

Agents can `send_to_skitch` and follow along with `machine_status`. The
protocol was reverse-engineered (see NOTICE), so avoid firmware updates.

## Necchi and VERITAS machines

Choose a machine in Settings › Machines and open a design. For the
**Necchi Logica NCH05AX**, the toolbar’s Send icon opens the same window
as the Brother Skitch PP1. The steps depend on the connection.

To practise offline, open **••• › Connect to a Simulated Machine**. The
title shows **Simulation**. Check placement and send a copy to the simulator.
Try a trial run, start, pause, move along the timeline and change threads.
**•••** holds playback speed and the design and hoop views. The status bar
brings the window back while the simulation runs. End the job and choose
**••• › Disconnect** to return to the machine. A simulation never sends
commands to hardware.

### Testing MyPatterns Wi-Fi

The **Necchi Logica NCH05AX** has an experimental Wi-Fi option under
**File › Send to Machine…**. The first version is
based on MyPatterns for Android 1.0.50 and has only been tested with
software receivers. Firmware compatibility and sew-out are unverified.

1. Put the computer and your idle machine on the same trusted Wi-Fi. Close
   MyPatterns so another client isn’t operating it. Select **Wi-Fi
   (experimental)** to search automatically. Allow local network access if
   the system asks. No address entry is needed. If no machine answers,
   ZigZag checks again every 20 seconds for up to ten minutes while the
   window is open. **Refresh** tries again immediately. Use **••• › Search**
   to start a new search after a machine has answered.
2. Choose **Test Connection** on the matching address. ZigZag checks the
   machine identity again and reads its status, hoop, stored design and,
   when available, current stitch. Expand **Machine details** for firmware,
   address and hoop. **••• › Refresh** repeats the check. A matching
   protocol reply is not proof of a physical machine or of its model.
3. Use an empty machine and a small test design. Choose the matching
   120 × 180 or 50 × 70 mm hoop. **Send Design** prepares a preview and
   freezes that copy. Only **Send** on the confirmation screen starts a
   real upload. The machine must still report an initialized, idle unit,
   the same identity, a matching hoop and no stored design.
4. **Transfer verified** means the machine reported matching size and
   checksum after the file packets were acknowledged. Check the machine
   before sewing. ZigZag does not clear data, change settings, switch pages
   or control the needle over Wi-Fi. If the transfer fails or is cancelled,
   inspect the machine before retrying. A partial file may remain.

The experimental encoder makes HSING12 in memory with a 1 MiB limit.
Runs stay separate. Explicit trims and a thumbnail are omitted. Use
**••• › Export PES…** to save a file to import in MyPatterns.

Discovery uses two limited IPv4 broadcasts on the active local network
to UDP 8888. Replies arrive on UDP 8889. Only matching replies with the
current client identity appear. Networks with client isolation, a VPN,
blocked broadcasts or a different reply format may show no matches.
**••• › Copy diagnostics** copies a bounded log of protocol events for testing.
It excludes packet contents, file names, addresses and device identifiers.

### Sending a file

For the **Necchi Creator C2000** or **VERITAS Isabelle**, click the Send
icon (**Export PES…**) or choose **File › Send to Machine…**. Save the
PES file to a USB stick, then plug it into the machine and import the file.
ZigZag remembers the folder while the stick is available.

For the **VERITAS Florence**, use the same command to save a PES file,
then import it in MyPatterns and send it from the app. These three
profiles open the save dialog directly and have no playback controls.

[Necchi’s app guide](https://www.necchishop.com/software-necchi-artist-toolkit/)
describes MyPatterns for the NCH05AX and Artist Tool cloud access for
the C2000. Local MyPatterns support on the C2000 remains unverified.
A discovery response alone would establish only the first exchange.
The **NCH01AX** needs conversion to ZHS in the vendor software.

## Working out undocumented commands

Thread tension isn't a Bluetooth setting on the Skitch: it's the tension
dial on the machine. Speed is fixed (about 400 stitches a minute). The
machine does report a block of settings, and Artspira has a settings
screen, so two tools are here for working out what else it can do:

- **Settings bytes** (in the Skitch window, under the machine's details):
  reads the settings block the machine reports. Read it, disconnect, change
  one setting in Artspira, close Artspira, reconnect and read again: the
  bytes that changed are marked. Every read is kept in
  `skitch-settings.log` beside the panel layout. On the command line:
  `zigzag skitch settings --label "what changed" --log settings.log`.
- **`zigzag capture FILE`** lists the Skitch conversation in a
  Bluetooth recording of Artspira, by command name, with changed settings
  bytes in [brackets] (`--all` for the upload and polling too, `--raw` for
  every ATT operation). It reads both:
  - **iPhone:** install Apple's *Bluetooth* logging profile on the phone
    (developer.apple.com › Bug Reporting › Profiles and Logs), restart it,
    plug it into the Mac, and in PacketLogger (Apple's *Additional Tools
    for Xcode*) choose File › New iOS Trace; save the trace (`.pklg`).
  - **Android:** Developer options › Enable Bluetooth HCI snoop log, then
    `adb bugreport` and take `btsnoop_hci.log` from it.

Writing settings stays out of ZigZag until a layout is known and a
write of the machine's own settings, unchanged, reads back the same.
