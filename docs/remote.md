# Use Tcode from other devices

Tcode runs on the machine that holds your projects, provider tools and terminal
processes. You can open that machine from another desktop, a phone, a tablet or
a browser. Native apps reach the machine over **Traverse**: one encrypted
connection per device, direct when the network allows it and through a relay
when it does not. The browser client is a direct-access page served by
`tcode-headless` on the same machine or LAN. For a shorter introduction, see
[Use Tcode from other devices in the README](../README.md#use-tcode-from-other-devices).
The plan behind this model is [#376](https://github.com/Tryanks/tcode/issues/376).

## Concepts

A connection is one of three kinds: a device opens a machine, two machines
hold a [direct link](#link-two-machines), or both ends are in a
[group](#machine-groups). A [shared space](#shared-spaces) lets a device into
part of one machine.

| Term | Meaning |
| --- | --- |
| Machine | The computer where Tcode runs providers and terminals and stores projects and threads. A desktop app is always a machine, and so is `tcode-headless serve`; what others may do there is its own setting (see [What a machine allows](#what-a-machine-allows)). A machine is identified by a key it generates once and keeps in `traverse.json` in its data directory; the public half is its **machine id** (64 hex characters). |
| Device | A desktop's window, a phone or a tablet running the Tcode app that opens one or more machines. A device also has its own key, kept in `device.json` in its data directory. The machine keeps an allow list of device ids; every connection is authenticated by that key, so a device that is not on the list is refused before any application data flows. |
| Invitation | A `tcode://pair?…` link, shown as a QR code and copyable as text. One kind is for this machine only, the other for one group. It carries the issuing machine's id, a random 16-byte secret, the Traverse instances the machine publishes to, its current relay and its UDP port — never an IP address or the machine's name; the format is [The invitation link](pair-link.md). Scanning or pasting the link is the whole pairing: an invitation lasts five minutes, admits one device or machine, is replaced by the next one of its kind and is invalidated after five wrong secrets. The issuing machine enforces all of this; Traverse never sees an invitation. |
| Space | A named set of projects on one machine, with a reusable pairing link. A device paired through that link becomes a member and sees only the space's projects and threads. The owner manages the projects and members. |
| Group | A set of machines and devices: a device in the group reaches every machine of it. A machine or device can be in several. See [Machine groups](#machine-groups). |
| Direct link | Two machines that reach each other and nothing else; see [Link two machines](#link-two-machines). |
| Reach | The groups a turn of a thread may use other machines through; see [What a turn reaches](#what-a-turn-reaches). |

Project files, provider processes and terminal processes stay on the machine;
devices receive the thread content and other data they need to show and
operate that work.

## Shared spaces

A space shares selected projects with trusted collaborators. Members run
commands with this machine's agents and permissions. This is scoped visibility
and control, not isolation: provider turns and terminals run under the machine's
account and can access what that account permits.

### Owner

1. Open **Settings → Shared spaces** on the machine, or from a
   full-access device connected to it, and create a named space.
2. Add existing projects in that section, or right-click a project or thread
   in the sidebar and choose **Share to «X»** for the space. Sharing a thread
   shares its project. Choose the checked item again to remove the project.
3. Copy the space link or let the member scan its QR code. A headless `serve`
   prints available space links at startup.
4. Turn off **Link enabled** to pause new joins, or regenerate the link to
   replace its secret. Manage members in the space's own settings: move a
   device to another space or remove it. Removing a member offers to regenerate
   the link as well, with that option selected by default.

A machine that accepts no connections by default admits no space member: the
link is refused and members cannot connect until it accepts connections again.

Adding or removing a project, moving or removing a member, or deleting a space
closes affected member connections. Devices reconnect with their current access;
a removed member has to pair again.

### Space permissions

Each space has its own permissions, under **Permissions** in the space's
dialog. They apply to every member of the space and to everything a member's
turn does through Tcode, including the subagents and `tcode_control` calls it
makes; the machine's own user is not bound by them.

- **Agents members may use**: the account profiles members can run, each with
  all its models or only the ones chosen, and for ACP the agents chosen. A
  profile, model or agent added later is not included until the owner adds it.
  A new space starts with none.
- **Permission modes**: *Any mode*; *No unrestricted mode*, which takes away
  modes that run everything without asking; or *Automatic review only*, which
  allows only modes where the agent's harness reviews actions itself (Claude
  Code's and Grok's Auto or Don't ask, Codex's Approve for me). Under automatic
  review, what the harness still asks during a member's turn is declined at
  once, and members answer no approval except leaving plan mode. pi, Cursor and
  ACP agents run everything unasked or in modes Tcode cannot tell apart, so
  they are unavailable under the last two settings. OpenCode's Normal mode
  counts as asking a person.
- **Terminals**, **Push, pull and pull requests**, **Preview this machine's
  local services**, **Computer use in members' turns** and **Open in an
  editor**: off in a new space.

A member cannot pick a profile, model or permission mode the space does not
allow, or send to a thread the machine's user switched to one. A message a
member queued waits, marked in the queue, while the space does not allow the
thread as it is, and goes once it does. Changing the permissions reconnects
the members; a turn already running finishes under the permissions it started
with.

These permissions scope what Tcode offers; they are not isolation. A terminal
or an editor gives a member a shell under the machine's account, from which a
member can run any agent with any setting; the dialog says so on those
switches. A space created before spaces had permissions keeps what its members
could do then (every agent and mode, terminals and git) until its owner
chooses agents.

### Member

Pair with the space link by scanning or pasting it like any invitation. The
connection banner shows **Space «X» · machine name**, and the space becomes a
choice of its own in the threads list (see [Machines side by
side](#machines-side-by-side)). The machine's section contains only the space's
projects and threads, with no **Add project** action. Members can create
threads and send turns in those projects, with what the space's permissions
allow (see [Space permissions](#space-permissions)). They can archive threads,
but cannot delete threads or projects, or change host settings, providers,
plugins or hosting. The machine's tab in Settings has **Archived Threads** and
**About**. Sidebar preferences and read state stay on the device.

Each device belongs to at most one space in this version. A device already
paired with the machine, fully or through a space, is refused as **already a
member** and keeps the access it has; the owner can move a member to another
space. The pairing screen says **This device is already paired with that
machine. Connect to it from Machines; to join this space instead, ask the
owner.** A paused, dead or missing space link says **This space link is paused
or no longer valid. Ask the owner to turn it back on or send a new one.** A
wrong secret says **The machine rejected this invitation; create a new one
there and paste it here.** A connection
failure that found no path to the machine asks for the machine's IP
address (see [When nothing finds the machine](#when-nothing-finds-the-machine)).
A malformed link says **That is not
a Tcode invitation link.** Pairing errors leave the device without new access.

### Link lifecycle and stored access

A space link is reusable and does not expire after one join. It dies after
five cumulative wrong secrets; the owner regenerates it to accept new members.
Pausing or regenerating the link, including after it dies, affects only new
joins. Existing members keep access until the owner removes them, deletes the
space or revokes their device. A removed member can join again with the old
link if it remains enabled and valid.

`traverse.json` is written as version 8, which holds every group the machine
is in with what the machine allows each, and marks the devices paired with the
machine itself. Versions 2 to 7, written by earlier releases, are read and
turned into that once:

- The one group the machine was in becomes its only group, under the
  machine's default. A device that was in the group stays in it, and is also
  paired with the machine itself where this machine brought it.
- A desktop whose **Let other devices connect to this machine** was off
  accepts nothing by default. A `tcode-headless` accepts connections.
- **Accept new devices** off pauses every space link of the machine and has
  no other effect: every invitation is accepted while it lasts.
- **List it on other devices** off is dropped; the machine is listed.
- Versions 3 to 6 did not hold what threads on other machines may do. A
  machine whose group's devices could operate it gets **Everything** if it
  accepted threads other machines start and **Let threads use tcode_control**
  was on, and **Nothing** otherwise. **Everything** is wider than what that
  machine allowed before, when threads on other machines could only start
  threads and reach the ones they started; choose **Start threads** to have
  that again. A machine its group's devices could only view keeps that, with
  **Nothing** for threads and no projects accepted. One they could not open
  accepts nothing.
- A version 2 file's paired devices get explicit full access, and the machine
  starts with no spaces.

An older build reads only the versions it knows, so it refuses a file this
build wrote.

A `tcode-headless` built without `web` has neither a window nor a browser
page, so nothing can change what it accepts. If such a machine carried a
closed or view-only setting over from an earlier Tcode, stop it, set
`view_only` and `invisible` under `roles` in `traverse.json` to `false`, and
start it again.

## Machine groups

A group is a set of machines that work together: a headless machine on a NAS,
a desktop, a laptop. Pair a phone with the group and it reaches all of them;
remove a lost phone from the group and every one of them drops it. A thread on
one machine can use the others. No machine is in charge: the machine that
started the group can stop or leave, and the others carry on.

The machines of a group, its devices and the threads on them act at one level
of trust. Every member can admit devices into the group, and a thread on one
may do on another what that machine allows the group. So a compromised member,
or a leaked group invitation, reaches the whole group. To let someone see only
some projects, use a [shared space](#shared-spaces), not a group.

Being in a group and accepting connections are separate. A machine can be a
member and accept nothing from the group: its window and threads still use the
others (see [What a machine allows](#what-a-machine-allows)).

### Several groups

A machine or a device can be in several groups at once, for example a laptop
in a **home** and a **work** group. The groups stay apart:

- A machine sends a group's members only that group's machines and devices,
  and lists for a device only the groups the device is in.
- A member of **home** does not see or reach **work** through the laptop both
  include.
- A turn on the laptop started from **home** uses only the machines of
  **home** (see [What a turn reaches](#what-a-turn-reaches)).
- The laptop has one default for what it allows and can set something else for
  either group.

The laptop itself, with every project and thread on it, is open to both groups
as far as its setting for each allows. A device that has access in more than
one way, through two groups or through a group and a pairing of its own, gets
the most open of them.

### Create or join

1. On the first machine, open **Settings → Machine group** in its own window
   (in the logged-in browser of a headless machine) and choose **Create
   group**, or **Create group** on **Machines** on a desktop. The dialog says
   **The devices paired with this machine come into the group too.** Its own
   window comes with it.
2. Create an invitation to the group: **Invite** beside the group on
   **Machines**, or **Create invitation** in **Settings → Machine group**.
3. On each other desktop, choose **Machines → Add…** (or **Settings → Machine
   group → Join group**, which opens the same page) and paste the invitation.
   Tcode recognizes it as **Invitation to a machine group**. **Let the
   group's machines use this machine** is on; off joins with **Accepts nothing
   from this group**. Then choose **Join «‹group›»**. If the join
   finds no path to the machine that issued the invitation, type that
   machine's IP address, as when pairing a device.
4. A desktop joins together with its own window: the window saves every
   member under the group on **Machines** and chooses the group (see
   [Machines side by side](#machines-side-by-side)).

A machine that joins brings its own window and the devices paired with it,
except those the group already has a record of. A device the group removed
stays removed, and comes back only by pairing again with a new invitation.

Only the machine itself creates, joins or leaves a group, in its own window or
its browser page.

### Invitations

There are two kinds of invitation:

- **This machine only**: a device that uses it is paired with this machine
  alone, whatever groups the machine is in; another desktop that uses it links
  the two machines (see [Link two machines](#link-two-machines)). Only the
  machine itself can create, show or revoke it.
- **A group**: a device that uses it joins the group, and a machine that uses
  it becomes a member. Each group has one, and every member shows the same
  link with the name of the machine that issued it (**From ‹machine›**).
  Creating a new one on any member replaces it.

The machine that issued an invitation checks its secret, so an invitation
works only while that machine can be reached, and is revoked there. In
**Settings → Machine group** a member sends **Revoke** to the issuer, or says
**‹machine› issued it and isn't connected**. A machine that accepts nothing
from the group has a member that does issue the invitation, and issues it
itself when no such member is connected.

A machine that accepts no connections asks before it creates an invitation to
itself: **Let other devices and machines connect?**, with **Allow and
invite**.

Leaving a group ends the invitation the machine issued for it. An invitation
is kept in memory only, and a restart ends it.

### Pair a device

Scan or paste the group's invitation: the device joins the group, and the
machine that issued it tells the others. The device saves every member under
that group on **Machines** and chooses the group (see [Machines side by
side](#machines-side-by-side)). An invitation to one machine only, or a space
link, never brings a device into a group.

A device the group admits is admitted by every member, to what that member
allows the group.

On a desktop whose window is a device of a group its machine is not in, as an
earlier Tcode could leave it, the machine joins the group by itself and
accepts nothing from it. **Machines** then says **This machine is now in
«‹group›» and accepts nothing from it.**

A machine updated from a Tcode that asked again on each machine may still
hold devices it refused then. They are among the group's **Devices** with
**Admit**, and stay refused there until you choose it. Nothing is added to
them any more.

### Remove and leave

**Remove everywhere**, on a device under the group's **Devices** in
**Settings → Machine group**, takes the device out of the group: each member
closes its connections and refuses it from the moment it hears of the removal.
A member that is offline hears it when it next reaches another member, and
admits the device until then. Only a new pairing brings the device back. A
member the device is also paired with directly, or shares another group with,
still admits it that way.

A member can remove another machine from the group. **Remove «‹machine›»
from the group?** lists the group's devices under **Also remove these devices
from every machine:**, with the devices that machine brought into the group
checked; the checked ones are removed from the group with it. The machine's
own window always goes with the machine. The window of the machine doing the
removal is not listed, and the device you are on reads **‹device› · this
device**. A machine that joined under an earlier Tcode did not say
which devices it brought, so none are checked for it: check them yourself.
Devices that share a label are told apart there by when they were paired
(**‹device› · paired ‹when›**), or by a short id where that is not known.
The removed machine hears of it the next time it reaches a member. It then
drops the devices it admitted only through that group, and forgets the group.

**Leave «‹group›»**, on the machine itself, tells the members and leaves the
group. The machine takes its own window out of the group and drops the devices
it admitted only through it; those paired with it stay, and so do its other
groups. The other members keep theirs. The machine also keeps the group's
record of what it removed: if it joins the same group again it takes its place
back, and the machines and devices removed before it left stay removed.

A removal holds against whatever is older than it. A member that was offline
meanwhile, or one that still holds an earlier state of the group, does not
bring a removed machine or device back; only a new invitation does, from a
member that has heard of the removal. A device keeps a removed machine out of
its list too, while a member that has not heard of the removal still lists
it.

Members reach each other over `tcode/group/1` on their own UDP port: at the
relay and addresses each reports for itself and the ones a connection last
used, and through the lookups of the Traverse instances the dialling machine
publishes to. They exchange each group they share when it changes and every
five minutes.

### Link two machines

Two machines can use each other without a group of their own. On one, create
an invitation to **This machine only**; on the other desktop, paste it in
**Machines → Add…**. Tcode recognizes it as **Invitation to one machine**, and
**Connect the two machines** links them. Each machine's window can then open
the other, and their threads can use each other, as far as each machine's
default allows. Each brings only its own window: no other device paired with
either one gains anything.

A link is a group of two, marked as direct. It is listed under **Directly
connected** on **Machines** and under **Connected to this machine only** in
**Settings → Remote**. It takes no further machine or device and has no
invitation. When either machine removes it, both sides forget it. Linking the
same two machines again replaces the earlier link.

**Make it a group…** in **Settings → Remote** gives the link a name and turns
it into a group. The devices paired with each machine come into it, and it can
invite others.

### Between machines

The members of a group also connect to each other over `tcode/1`, each under
its own machine key, to ask each other for work: to start a thread, to read
or operate one, to hand a project over, to report back. Such a connection
names the group it is made through. A machine admits it only when both
machines are current members of that group, serves it nothing a device opens,
and refuses a device's connection that asks as a machine. Each machine
decides for itself what a group's threads and devices may do on it (see
[What a machine allows](#what-a-machine-allows)). Between two machines that
share several groups, a call goes through the one the other machine is most
open to, among those the turn may use.

What one machine owes another arrives whatever those settings say: a
subagent's report, question or approval request to the thread that started
it; that thread's answer, cancel, interrupt or settle; a watch that has
fired; word that a thread was deleted, or moved to another machine. It is
kept and sent again, when the other machine is back and every ten minutes,
until that machine has it, says the two threads no longer have to do with
each other, or shares no group with this one any more. An interrupt applies to
the turn it was sent for and an answer to the question it answers: arriving
late, they do nothing to a later turn.

### Label a machine

Any member can give any machine of the group a label and an icon of one or two
characters, and they show on all your devices and machines in the group. Set
them in any of these places:

- **Settings → Machine group**: **⋯ → Set label…** and **⋯ → Set icon…** on
  the machine's row under **Machines**.
- **Settings → Remote → More**, on the machine's own tab.
- **Machines**: **⋯ → Set label…** on the machine's row, offered while the
  window has that machine or another machine of its group open.

The dialog, **Label for «‹name›»**, ends with **Save**. Leave the field empty
and the machine goes by its own name again.

The label is shown wherever the machine is named: its heading in the sidebar,
the **Machines** page, the move dialog, the cards of threads started on it, its
tab in Settings and a browser page opened on it. The icon is the machine's
square in the sidebar's row of machines; without one the square shows
characters of its name. The label does not change the machine's own name, which
is **Machine name** in **Settings → Remote → More** in that machine's window.

### What a machine allows

**Settings → Remote** on each machine holds what the machine accepts, under
**Who can come in**. This is the machine's default, for the devices paired
with it, its direct links and every group that has no choice of its own:

| Setting | What it does |
| --- | --- |
| **Other devices and machines can connect** | Off: the machine accepts nothing. The settings below are hidden and keep their values. A desktop starts with it off, `tcode-headless` with it on. |
| **People on them can** | **Operate** (at first): a device does what the machine's own window does, except what only the machine itself changes. **View**: a device reads and changes nothing. |
| **May update Tcode here** | Shown under **Operate**; on at first. Off: no other machine or device can have this machine update Tcode. Its own window, its browser page and its own automatic updates still can. |
| **Threads on other machines can** | **Nothing**, **Read**, **Start threads** or **Everything** (at first); described under [Use another machine from a thread](#use-another-machine-from-a-thread). It never limits people, and **People on them can** never limits threads. |
| **Accept projects moved here** | On at first. Off: no project can be moved to this machine, and it refuses a new move. A move already under way can still be checked and cleaned up. |

For each group, the machine's own row in **Settings → Machine group** chooses
**Follow default**, **Accepts nothing from this group** or **Custom…**, which
has the same settings for that group alone. The values of a custom choice are
kept when the machine goes back to another one. Whether this machine's own
threads may use other machines is **Let threads use the other machines of the
group**, in **Settings → Control**.

A setting applies at once. Changing who may open or operate the machine
disconnects the devices whose access changed; they reconnect under the new
setting, a window that was already open included.

Only the machine itself, in its own window or its browser page, changes:

- what it accepts, by default and for each group;
- which groups it is in: create, join and leave;
- its direct links, and the invitation to this machine only.

On another device these show as text. A device that may operate the machine can
change everything else on it, its other settings, projects and spaces included.
For a group it is in, it can rename the group, create and revoke the group's
invitation, admit and remove devices, remove machines, set labels and icons,
and turn a direct link it is in into a group. It cannot remove a device that is
paired with the machine only.

Each machine has its own tab across the top of **Settings**, with this machine
first (**This device** on a phone). For a machine the device cannot reach
now, or one it may only view, the tab stays and says why in place of what it
cannot show; **Archived Threads** and **About** stay for one it may view.

**View.** A device can open the machine and read what is on it: its projects,
threads and what is in them, files, Git status and diffs, settings. Every
command is refused: no message, approval or answer, no new thread, no change to
a project or a setting. No terminal, no upload, no Preview tunnel, no editor
connection, no browsing of the machine's folders. On the device, the machine's
heading says **View only**, its composer is disabled and says to change it on
that machine itself, approvals and questions show but cannot be answered, no
rewind, fork, retry or plan option is offered, nor any action on a subagent,
and the checkout row shows the branch as text. The machine's own window is not
affected: it operates the machine as before and can still open the group's
other machines. Space members are not affected, and neither is a browser logged
in to a headless machine.

**Accepting nothing.** While a machine accepts nothing from a group:

- the group's threads can do nothing there, and their list of machines leaves
  it out;
- the group's devices cannot open it and do not list it in the sidebar. On
  **Machines** and in **Settings → Machine group** it is still a member,
  marked **Accepts nothing**. A device that also shares another group the
  machine is open to uses that one. The device is still paired, and has the machine back by itself once the machine accepts
  connections from the group. A link to the machine opens nothing and says
  **‹machine› accepts nothing, so it can't be opened from here**;
- no project can be moved to it from the group, and nothing in the group can
  update it.

The machine's own window still opens and operates the group's other machines,
its threads still use them, and what machines owe each other still arrives
both ways. It is still a member, and another member can still remove it.

The **Machines** list in **Settings → Machine group** says of each machine
what it accepts from the group (**operate · threads all · accepts projects**),
or **Accepts nothing**. Each machine there, and each device in a machine's
device list, shows the Tcode version it last reported. A machine or device
that reported none runs Tcode 0.5.9 or older.

### Different versions

Machines and devices are updated one at a time, so two versions meet. This
version speaks protocol 48 and connects to every version back to protocol 40,
which is Tcode 0.6.0. A newer Tcode shows all of an older one. An older Tcode
connected to a newer one shows what it can read: what it cannot, it marks as
unreadable or reports as not supported by this version, and says that updating
this app shows the rest.

Tcode 0.5.9 and older do not connect to 0.6.0 and later in either direction.
The newer side says **This machine runs Tcode 0.5.9 or older**; the older
side says **Protocol mismatch**. Update the older one by hand, once: from
0.6.0 on, each side tells the other its version, and names which one to
update.

Earlier versions know one group per machine. When one meets a machine on this
version:

- It is told of one group: the first the two share that is not a direct link.
  What it asks about a group without naming one is applied to that group.
- A call from its threads names no group. The receiving machine applies the
  most open of what it allows the groups they share, and the turn that starts
  uses every group they share.
- Its **Let other devices connect to this machine**, **Accept new devices**,
  **List it on other devices**, **New invitation** and role settings are
  refused when a device sends them to a machine on this version.
- An invitation it issues to itself alone does not say that its machine can be
  linked. Pasted on a desktop, it pairs the desktop's window with that machine
  as a device.
- An invitation it issues to a group works, and other members do not show it.
- A machine below protocol 45 lets threads on other machines start threads on
  it and reach those threads, and refuses the rest. It takes no attachments
  with a thread started on it or a message sent to one: the call is refused,
  not sent without them.
- A watch ended because a machine narrowed what threads may do may arrive on
  it as an empty message.
- A removal or a new invitation that only older members have seen may not
  hold on every machine. Invite again from a member on the current version;
  until then the device or machine stays out, never in.

### Use another machine from a thread

A thread can use the other machines of its groups: read and operate their
threads and projects, and start threads there to run work where that
machine's code, tools or hardware are. A thread does this through
`tcode_control`:

- `list_machines` lists the other machines this turn can use (see
  [What a turn reaches](#what-a-turn-reaches)): each one's id, its name,
  whether it answered, what it lets threads do, whether it takes projects, and
  whether it runs the same protocol. A machine that accepts nothing from the
  group is not listed.
- Every tool that a thread uses on its own machine to read or operate threads
  and projects takes a machine too, and then runs on that machine: the ids in
  the call and in its answer are that machine's. A thread there is linked as
  `tcode-thread://<thread_id>@<machine_id>`, a project as
  `tcode-project://<id>@<machine_id>`, and a model as
  `tcode-agent://…?machine=<machine_id>`; a link you give a thread with a
  machine in it is read or used on that machine.
- `start_thread_on_machine` starts a thread with a first message in a project
  that machine already has.

`start_thread_on_machine` is a tool of its own, separate from `start_thread`:
whether a call needs your approval is the Harness's permission mode to decide
for each of them, as for any other tool. Calls that cannot be undone or leave
the machine are for the user to ask for on every machine; that is an
instruction to the model, not something Tcode enforces. A thread is offered
`list_machines`, `start_thread_on_machine` and the machine of the other tools
only while **Let threads use tcode_control** and **Let threads use the other
machines of the group** are on in **Settings → Control** (the second is on by
default) and this machine is in a group or has a direct link. With either off,
threads on this machine cannot see or use the other machines.

The thread starts in a project the other machine already has, on that
machine's code as it is there. Its first message goes with it, and so do its
attachments, which the other machine keeps in its own attachments folder; a
message sent to a thread there carries its attachments the same way. Other
files do not go. That machine's Harnesses, models, profiles and
**Settings → Control** apply, including the models listed under **Available
models** there, which limit the threads the group's other machines start.

The thread runs as a thread this machine starts does: a subagent with the
permissions **Who answers a subagent's approvals** gives subagents in
**Settings → Control** on that machine, and its approvals answered as that
setting says; a thread started without `subagent` with the project's own
defaults there.

Started without `subagent`, the thread is an ordinary thread of that machine.
Started as a subagent, it is still an ordinary thread there, and its report,
approval requests and questions come back to the thread that started it as
messages. The started thread:

- is in the sidebar under its own machine's section, and any device open on
  that machine can answer it;
- says who started it: its log names the starting thread as **‹thread› on
  ‹machine›**, and a subagent's header has an arrow back to its starter, which
  is disabled while that machine is not open in the window (**‹machine› is
  not open in this window**);
- has its approvals and questions answered there, in its own thread. On the
  starting thread's card they read **Answer it in its thread on ‹machine›**.

The starting machine can be off or out of reach meanwhile. A report made then
is kept and sent again until the starting machine's thread has taken it; a
cancel, an interrupt or a settle that cannot reach the machine is kept and
sent when it can. The starting thread's card names the machine, and shows:

- **Cannot be reached** when the machine is out of reach and the thread was
  running when last heard, with **‹machine› has been out of reach since
  ‹time›; the thread may still be running** (or **‹machine› cannot be
  reached; the thread may still be running**);
- **Will be cancelled when ‹machine› is back**, **Will be interrupted when
  ‹machine› is back** or **Will be settled when ‹machine› is back** for what
  waits to be sent;
- **Its machine left the group** once the thread's machine is no longer a
  member.

A subagent started on another machine is a row in the **Subagents** view of
its starter, which opens the thread on its machine and offers what a local
subagent's row does, by its state: **Stop subagent** while it runs, **Settle
subagent** once it reported or failed, and **Cancel subagent** (which asks
**Cancel this subagent?** first) while it runs or waits to be settled. A full
device alone can send them. When the machine cannot be reached the action is
kept, the row says it will be done when the machine is back, and it is not
offered again; nothing is offered once a cancel is waiting.

A machine takes another to have left the group only when the group's own
record holds it as removed. A machine that merely refuses it as a non-member,
as one restored from an old backup would, only pauses what is sent to it.
When the machine that started a thread leaves or is removed from the group,
the thread carries on there as an ordinary thread and owes no report.

What threads on other machines may do on this one is set by **Threads on other
machines can** in **Settings → Remote**, or by this machine's own choice for
the group the request comes through (see [What a machine
allows](#what-a-machine-allows)). It is one of four:

- **Nothing**: nothing. A machine that accepts nothing from the group gives
  its threads nothing whatever is chosen.
- **Read**: read any thread and project here, and list and search them.
  Nothing that changes something, watches or starts a thread.
- **Start threads**: list the projects and models, start threads here (not by
  forking one), and of the threads here only those their own machine started:
  read and search them, send them messages, interrupt, cancel, steer a queued
  message or drop one, watch them, answer their questions, and answer an
  approval or settle a subagent their own thread started here. Other threads
  are not listed or counted, and cannot be reached.
- **Everything**, the default: what a thread of this machine may do, by the same
  rules; a thread answers approvals only of its own subagents, and a model
  change is checked against this machine's models.

A refusal names the setting that refused it, which tools call **Inbound**
(**off**, **read only**, **dispatch only** or **all**). Narrowing the setting,
or accepting nothing from the group, ends the watches that fall outside it that
have not fired; the watching thread is told the watch ended. The setting limits
only what threads on other machines ask directly: a thread one of them started
here then runs as this machine's own thread does. What one machine owes
another, such as a report, an answer it was asked for or a cancel of its own
subagent, arrives whatever the setting. A message from another machine is never
the user's consent: what it does here is done as an agent's.

### What a turn reaches

Each turn carries the groups it may use other machines through, decided by
where its message came from:

| The message came from | The turn can use |
| --- | --- |
| The machine's own window, or its browser page | Every group the machine is in, and its direct links |
| A device, with one group chosen in its threads list | That group |
| A device, with no single group chosen | The groups both the device and the machine are in |
| A device paired with this machine only, or a space member | No other machine |
| A thread on another machine | The group its request came through |

The agent sees only that: `list_machines` leaves out every other machine, and
a call that names one is refused (**«‹id›» is not a machine this thread can
use**). What a turn starts carries the same groups on: its subagents and the
threads it creates, their reports, its watches, the commands it runs in a
terminal, and messages waiting in a queue. A person's next message sets the
thread's groups again.

The groups are kept with the thread, so a restart of the machine does not
widen them. A thread that has none recorded, from an earlier Tcode, gets every
group, or the groups shared with the machine that started it. A project moved
to another machine keeps for each thread only the groups both machines are in.

This is not a security boundary. It keeps an agent started from one group from
seeing and using the machines of another. An agent runs as the machine's own
user, and on a machine that is in both groups it can reach whatever that
account can.

### Move a project to another machine

A project can move to another machine this one shares a group or a direct link
with, with all its threads. **Move to machine…** is in the project's context
menu in the sidebar (right-click the project row) on a full-access device of
the machine that holds the project, once that machine has another machine to
move it to, whether or not that machine takes projects. Quick chats do not
move. While a project is moving, the item reads **Show move…**.

The dialog **Move “‹project›” to a machine** has these parts:

- **Machines**: the other machines of its groups. One that accepts moved
  projects is chosen by clicking it; the machine then says what stands in the
  way, under **Cannot move now**. The others are listed and cannot be chosen,
  with the reason: the machine does not accept projects moved to it, or it
  accepts nothing from the group. Both are changed on that machine (see
  [What a machine allows](#what-a-machine-allows)).
- **Location**: the folder the project goes to, on the other machine. It is
  that machine's path (`~` is that machine's home), which must not exist yet
  or be empty, and must not be inside one of its projects. It starts as the
  folder that machine keeps new projects in, with the project's name.
- **Code**: what goes: for a repository the number of branches and about how
  much (**‹n› branches · about ‹size›**), with how many checkouts have
  uncommitted changes; for a folder that is not a repository, its size; for a
  project inside a larger repository, **Part of a larger repository**.
- **Threads**: how many, and how many of them archived.
- **Ignored files**: the files `.worktreeinclude` names that Git ignores, when
  there are any. **Bring ‹count› ignored files along** is on by default, and
  the dialog names the first six. Other ignored files stay.
- **Path**: **Goes through a relay; a large project will be slow.** when the
  other machine can be reached only through a relay; **Move** then asks
  **Move over a relay?** first.
- **Cannot move now**: what the machine holding the project and the chosen
  machine say is in the way. **Move** is available once they have answered;
  pressed while something is still in the way, nothing starts and the
  dialog says why: the chosen machine's own reason when it refuses, or
  **Something now stands in the way; see below.** with the list asked for
  again. A reason is one of:
  - **Quick chats stay with their machine.**
  - **The project's folder is inside a larger repository, which is not this
    project's to move.**
  - **‹n› threads are running.** (A count of one reads in the singular: **1
    thread is running.**, **1 approval or question is waiting.**, **1 thread
    has queued messages.**, **1 terminal is open.**)
  - **‹n› approvals or questions are waiting.**
  - **‹n› threads have queued messages.**
  - **‹n› terminals are open.**
  - **A merge or rebase is unfinished in ‹path›.**
  - **The thread “‹thread›” works in ‹path›, which is gone or is not part of
    this project's repository, so the move cannot take it along.** A thread
    is never moved to some other folder in its place.
  - **‹machine› does not take projects from the group now.**
  - **‹machine› cannot be reached.**
  - **‹machine› runs a different Tcode version.**

  After **Move**, the other machine can still refuse: **‹machine› already has
  one of this project's threads.**, or a folder that cannot take the project
  (**That folder cannot take the project: ‹reason›**). The dialog says so and
  stays open.

The move goes on after the dialog is closed. While it runs, the project is
read-only on the machine it leaves: its threads can be read and not changed,
no new thread starts in it, and its composer says **This project is moving to
‹machine›.** A request from another device or machine to start a thread in it
or to operate one of its threads is refused with **This project is moving to
another machine; wait for the move to end or cancel it.** Nothing is removed
there until the other machine has everything.
The project's row shows how far the move is (**Moving to ‹machine› ·
Preparing…**, **· ‹n›%** while it sends, **· Finishing…**), and **Show move…**
opens **Moving “‹project›”** with the same line, a bar and how many bytes are
sent. A move over a bad link continues from what the other machine already
holds. A move is kept in the machine's store: it resumes after an
interruption and after a restart of either machine.

**Cancel move** asks **Cancel moving ‹project›?** and stops the move before the
other machine finishes: nothing has been removed, the other machine discards
what it received, and the project is as it was. If the other machine cannot be
told then, it is told when it can be reached. If the move finishes while that
question is open, it closes; a cancel that arrives after the move finished
reads **The move had already finished.**

A paused move waits, and its line says why. Three reasons continue by
themselves, trying again after five seconds at first and then at longer
intervals up to two minutes: **‹machine› cannot be reached; the move continues
when it can**, **‹machine› no longer accepts projects; the move continues once
it does** and **This machine reaches no group now; the move continues when it
does**. Three wait for you: **Paused: ‹machine› runs a different Tcode
version**, **Paused: ‹machine› is no longer in this machine's group** and
**Paused: ‹reason›** for any other failure. Press **Try again** to retry at
once, or **Cancel move**. The line keeps its reason until the other machine
answers. On the project's row it is shortened (**‹machine› cannot be
reached**, **‹machine› takes no projects now**, **No group reached**,
**Paused: different Tcode version**, **Paused: not in the group**, or
**Paused**); **Show move…** has the whole sentence. A machine that vanishes without closing its connection is noticed
when the connection's idle limit of 30 seconds ends.

When the other machine was told to finish and has not answered, the move reads
**‹machine› was told to finish and has not answered. This project stays
read-only here until it does.** The move keeps asking. **Cancel move** is
replaced by **Continue here anyway**, which asks **Continue with ‹project›
here?** and warns: **If ‹machine› did finish, the project will exist on both
machines.**

The machine holding the project says how each move it ran ended, so a window
that was away when a move ended still shows how. When the move ends and its
progress dialog is open, the dialog says how:
**Moved to ‹machine›.**, **The move was cancelled.** or, after **Continue here
anyway**, **Continuing here. If ‹machine› finished, the project is on both
machines.** With no such dialog open, a notice says **‹project› moved to
‹machine›**, with **Open** where the window has that machine open, or **Move of
‹project› was cancelled**.

What a move could not clear away afterwards, on either machine (its parts, its
temporary refs in the repository, what the other machine received), is
reported as **A project move left something Tcode could not remove: ‹what and
where›**. If the machine cannot read its own records of moves when it starts,
it says so as for any file of its own it cannot read, and starts or takes no
move until it can.

What arrives on the other machine:

- the project, at the location chosen, and every thread, archived ones
  included, with the same id, its history and its attachments; a thread keeps
  its profile where the other machine has it for the same Harness, and
  otherwise takes the Harness's own;
- for a repository, its history and every branch, and the state of each
  checkout as it was: uncommitted changes, what was staged and untracked
  files that are not ignored; the worktrees Tcode made for threads, each in
  the place that machine keeps them;
- the ignored files `.worktreeinclude` names, unless left out.

What does not:

- Git LFS files and the contents of submodules;
- settings, logins and the project's icon and permission defaults;
- terminals (none can be open) and the Harness's own sessions: each thread
  starts a new session with its Harness on its next turn there and is given
  the conversation so far. A thread shows **Moved in from ‹machine›** where it
  arrived.

The folder on the machine it left stays on that disk as it was, and the project
is no longer in Tcode there; the worktrees Tcode made for its threads go with
the threads. A moved thread's old link, a pane showing it and the thread a
window remembered follow it to the machine it is on when the window shows that
machine, through every machine it lived on if it moved more than once; an old
link to the project leads to the project it became. Otherwise the thread says **This thread moved to ‹machine›.** with
**Open ‹machine›**, and a new thread that was being started in the project
says **This project moved to ‹machine›.**, whose **Open ‹machine›** opens
that machine with a new thread in the project there. A project inside a larger repository, and quick chats,
do not move.

## Use the desktop app as the machine

1. Open the desktop app on the machine where your projects and agent CLIs live.
   Configure the providers and add your projects there.
2. Open **Settings → Remote**. Under **More**, set **Machine name** (shown to
   devices) and open **Traverse** to choose the sources: switch **Official
   Traverse** on or off, and add a **Self-hosted Traverse** by its base URL;
   each added instance has its own switch and can be edited or removed. Turning
   every source off leaves only the LAN and an address typed on the device. A
   switch, addition or removal applies at once and an edited URL when its
   field is left, restarting the endpoint if it is running.
3. Turn on **Other devices and machines can connect** in the same place, and
   choose what they may do (see [What a machine
   allows](#what-a-machine-allows)). It starts off. The desktop binds its
   Traverse endpoint to UDP port `47420` on all IPv4 and IPv6 interfaces (IPv4
   only where IPv6 is unavailable) while this is on, while it is in a group or
   has a direct link, or while an invitation to it lasts. The fixed port keeps
   the invitation's port, firewall rules and the LAN lookup of paired devices
   valid across restarts. The desktop advertises the port on the local network
   as `_tcode._udp` while it accepts something or has an invitation out (see
   [Finding the machine again](#finding-the-machine-again)). Allow that UDP
   port through the machine's firewall for direct LAN connections; a relayed
   connection needs only outbound access.
4. Create the invitation: **Invite…** beside **This machine** on **Machines**
   (the sidebar entry under the search field), or **New invitation** under
   **Invitation to this machine only** in **Settings → Remote**. On
   **Machines** the dialog offers **This machine only** and **Join «‹group›»**
   for each group. Scan the QR code with the phone, or use **Copy invitation
   link** and paste the link into Tcode on the other device. The QR
   is redrawn with the machine's current relay while the invitation is valid,
   so a link copied a minute later still works. If the machine accepts no
   connections, the dialog says so and offers **Accept connections**.
5. Check **Connected to this machine only** in **Settings → Remote** after
   pairing, or the group's **Devices** in **Settings → Machine group**. Each
   row shows the device's name and operating system (for example
   `Xiaomi 15 · Android 15`) and **LAN**, **Tunnel**, **Relay (‹region›)** or
   **Offline**. Use **Remove** to withdraw a device's access.

The machine keeps serving its devices whatever its own window shows. The
desktop app accepts native devices only; it does not serve the browser app.

## Run Tcode without the desktop app

For a NAS or homelab, use the published Docker images and the commented
[Compose template](../docker-compose.yml). The [Docker guide](docker.md)
covers persistence, agent selection, login and `PUID`/`PGID` ownership.

### Install and start

On Linux, this command does steps 1 and 2
([what it installs and how to remove it](install.md#linux)):

```sh
curl -fsSL https://raw.githubusercontent.com/Tryanks/tcode/main/install.sh | sh -s -- --headless
```

1. Download an archive from
   [Releases](https://github.com/Tryanks/tcode/releases). Names follow
   `tcode-headless-<version>-<platform>-<arch>`: Linux uses `.tar.gz`, macOS and
   Windows use `.zip`; platforms are `linux`, `macos`, `windows`, and
   architectures are `x64` or `arm64`. Windows contains `tcode-headless.exe`.
2. Extract the archive and install the executable. For Linux x64, replace
   `VERSION` with the release version without its leading `v`:

   ```sh
   tar -xzf tcode-headless-VERSION-linux-x64.tar.gz
   install -d "$HOME/.local/bin"
   install -m 755 tcode-headless "$HOME/.local/bin/tcode-headless"
   ```

3. Install and authenticate your agent CLIs under the account that will run
   Tcode. Ensure that account's `PATH` includes them and that it can access your
   project directories.
4. Start Tcode with a persistent data directory:

   ```sh
   "$HOME/.local/bin/tcode-headless" serve \
     --name build-server \
     --data-dir "$HOME/.local/share/tcode-host"
   ```

   Startup prints `Machine id: …`, then the invitation: its remaining
   lifetime, `Relay: …` (or `Relay: none (LAN only)` with Traverse off), the
   machine's current `Addresses:`, the `tcode://pair?…` link and its QR code.
   The addresses are for you to read, not part of the link: type one on a
   device that cannot find the machine (see
   [When nothing finds the machine](#when-nothing-finds-the-machine)).
   With Traverse on, `serve` waits up to five seconds for a relay before
   printing the invitation, so the link names one and works off the LAN. It then prints
   **Set a password on first open** or **Password protected** and
   `Browser: http://127.0.0.1:47420/`, the browser page (see
   [From a browser](#from-a-browser)).

   `--traverse official` (the default) or `--traverse https://traverse.example`
   names a Traverse source; repeat the option to publish to several
   (`--traverse official --traverse https://a.example --traverse
   https://b.example`), or give `--traverse off` alone for none; see
   [Traverse](#traverse). `--browser-listen ADDR:PORT` binds the browser page
   elsewhere; `serve` refuses a bind
   beyond loopback until a password exists and exits before starting anything
   else. To preset the browser password, supply `serve --password PASSWORD`
   or set `TCODE_PASSWORD` in the service environment; the CLI option takes
   precedence. A preset updates the password on startup and keeps existing
   browser tokens.
5. The headless machine binds its Traverse endpoint to UDP port `47420`
   (`serve --port PORT` binds another; `serve` fails at startup when the port
   is taken, for example by the desktop app hosting on the same machine) and
   prints it as `UDP port:`. The port is fixed so that the invitation's port,
   firewall rules and the LAN lookup of paired devices survive restarts, and
   the machine advertises it on the local network as `_tcode._udp` (see
   [Finding the machine again](#finding-the-machine-again)). For direct LAN
   connections allow inbound UDP to that port; a relayed connection needs
   only outbound access.
6. To see the invitation again while it is still valid, run in another shell
   on the same machine:

   ```sh
   "$HOME/.local/bin/tcode-headless" pair --data-dir "$HOME/.local/share/tcode-host"
   ```

   `pair` reads `invitation.json`, which `serve` keeps current in the data
   directory: written whenever an invitation to this machine only is made, at
   startup or from the logged-in browser, and removed once it is used, revoked,
   expires or `serve` stops. Invitations to a group are not written there.
   `pair` cannot mint one: when it reports no valid invitation, create one from
   the logged-in browser's **Settings → Remote → New invitation** or restart
   `serve`.
7. The logged-in browser's **Settings → Remote** is this machine's own page: it
   shows the invitation QR and link, creates and revokes invitations, sets what
   the machine accepts, lists the devices paired with it with their path, and
   removes them: the native devices and the browsers logged in to this
   machine. A headless machine accepts connections until **Other devices and
   machines can connect** is turned off there; that is saved in
   `traverse.json`. **Settings → Machine group** creates a group, which other
   machines join with its invitation.
8. Open this machine from another device using the instructions below. To
   prepare projects with the local desktop UI, stop `tcode-headless` first and
   open the desktop app with the same data directory. Do not run two local Tcode
   processes against the same directory.

On Unix, Ctrl-C requests shutdown and a store flush. The CLI reference is:

```sh
tcode-headless --help
```

Add the installed directory to your `PATH` to use that short command. Help is a
top-level option; the subcommands do not accept `--help`.

To change or reset the browser password, stop the headless process, then run:

```sh
tcode-headless set-password --data-dir /path/to/tcode-host --password NEW_PASSWORD
```

`TCODE_PASSWORD` also supplies the password for this command. Existing browser
tokens remain valid by default, so logged-in browsers stay logged in. Add
`--revoke-tokens` to invalidate every browser token, then restart the host.
Update any service preset too, or it will replace the password on the next
startup. Do not run this command against a data directory used by a running
process. The password and browser tokens are separate from native pairing:
`set-password` never changes the machine key or the device allow list.

### Data directory

The `tcode-headless --data-dir` option takes precedence over `TCODE_DATA_DIR`.
Without the option, `TCODE_DATA_DIR` selects the store; otherwise Tcode uses
`~/.tcode` on every platform. This includes settings,
threads, the machine key and allow list (`traverse.json`), browser login
records (`remote.json`), the cached Traverse manifest and the current
invitation. It does not move project working directories into the store.

For example, this selects the same store as the explicit path above:

```sh
TCODE_DATA_DIR="$HOME/.local/share/tcode-host" \
  "$HOME/.local/bin/tcode-headless" serve --name build-server
```

Keep this directory across restarts and back it up: the machine key is the
machine's identity, and a device stays paired with that key, not with an
address. Use a separate directory for a separate machine identity. The desktop
app also honors `TCODE_DATA_DIR`, including as a device when adding or
connecting to a machine.

Earlier versions kept the data directory in the platform app-data directory
(`~/Library/Application Support/tcode`, `~/.local/share/tcode`,
`%APPDATA%\tcode`). When neither the option nor `TCODE_DATA_DIR` is given, the
first start of this version moves that directory into `~/.tcode`, provided
`~/.tcode` holds no data yet; `serve` prints its progress, Ctrl-C stops it
without losing anything, and the next start continues. `LEGACY_TCODE_DATA_DIR`
names another directory to move from, and moves it even into a data directory
chosen with `--data-dir` or `TCODE_DATA_DIR`. A name present in both
directories stops the move before anything is moved. Until the move is done,
`set-password` refuses to write into the new directory.

### Run with systemd

On a Linux system with systemd, create a user unit at
`~/.config/systemd/user/tcode-headless.service`. This example uses the
executable and data directory above. Extend `PATH` with the absolute directories
containing your agent CLIs; a service does not read your interactive shell
setup.

```ini
[Unit]
Description=Tcode without the desktop app

[Service]
Type=simple
WorkingDirectory=%h
Environment=PATH=/usr/local/bin:/usr/bin:/bin
ExecStart=%h/.local/bin/tcode-headless serve --name build-server --data-dir %h/.local/share/tcode-host
Restart=on-failure
RestartSec=5
KillSignal=SIGINT
KillMode=mixed
TimeoutStopSec=60

[Install]
WantedBy=default.target
```

Where the user manager is reachable, `serve` prints `Agent scopes:` and starts
agents, terminals and SSH sessions in scopes of their own under
`app-tcode-agents.slice`, so that one of them running out of memory does not
take the service with it. The scopes stop when the service stops, crashes or
restarts. Closing a terminal or an agent stops everything left in its scope;
what an SSH session leaves running stays until the service stops. A
`tcode-headless` run as a service of the system manager keeps its children in
that service instead.

`SIGINT` uses Tcode's shutdown-and-flush path. Stop any foreground Tcode process
using the same data directory, then load and start the service:

```sh
systemctl --user daemon-reload
systemctl --user enable --now tcode-headless.service
journalctl --user -u tcode-headless.service -f
```

Treat the journal as sensitive: startup prints the invitation link, and the
link is the secret. Configure user lingering through your system administrator
if this service must run after logout. Reprint the invitation with the same
`pair` command above while it is valid.

`Restart=on-failure` starts `tcode-headless` again when it exits with a
failure. That includes its host stopping unexpectedly: it then prints
`tcode-headless: the host stopped unexpectedly` and exits with status 1
instead of staying up without a host. A stop it was asked for, with `SIGINT`
or `SIGTERM`, ends with status 0 and is not restarted.

Whether a machine that starts again goes on with the threads that were working
is **Settings → Threads → Continue threads when Tcode starts again**, a setting
of the machine that is off by default. With it on, the machine continues by
itself the threads that were interrupted when it stopped, whether it quit,
restarted to update or crashed. A thread it continued this way that a crash
interrupts again before it finished a turn is left for a person, and so is
every turn started from a shared space. With it off, each interrupted thread
waits for a person: an app connected to the machine lists them in a notice
with **Continue** for one thread, **Restore all** for several, and **Ignore**.

### Updates

A released `tcode-headless` looks for a newer release when it starts and every
six hours while **Settings → About → Check automatically** is on. In a
directory its own account can write, such as `~/.local/bin` above, it downloads
the package named in that release's signed `tcode-release.json` into `updates/`
in its data directory, checks it and runs it once for its version. It does not
restart by itself: it replaces its executable when **Settings → About** on
a connected app, or another machine of its group, asks for the update. Asked to
update when idle, it waits until no thread, terminal or background task is
running. On Linux and macOS it then restarts in the same process, so the
systemd unit above keeps tracking it.

The replaced executable stays beside the new one as `tcode-headless.previous`
until the next update. To go back, stop the service, move it over
`tcode-headless` and start the service.

**Machines → Update all** on any paired device, phones included, asks every
machine it is paired with to update. It asks each one directly, so the machine
does not have to be open on that device. Each installs the update and restarts
once nothing is running there; **Restart now** on a machine's row does not
wait, and the threads it stops are continued after the restart when that
machine's **Continue threads when Tcode starts again** is on (see [Run with
systemd](#run-with-systemd)), or wait to be restored when it is off. A machine
that cannot update itself says why on its row. A Mac running the desktop app
saves the disk image to its Downloads folder instead, to be installed there.
**Settings → Machine group** has the same buttons for the machines of a group.

An update is offered once its release is public. Until then the top of
**Machines** names the latest public release and when it was looked up, with
**Check for updates**, and each machine's row says whether it runs that release
or a newer one.

In a directory that belongs to another account, such as `/usr/local/bin` for a
service that does not run as root, it downloads the update and shows a `sudo`
command. Run that on the machine, then choose the restart in the same place;
requests from the group are refused.

Version 0.5.9 and older have no updater. Install 0.6.0 over them by hand, once.

Turn off **May update Tcode here** in **Settings → Remote** on a machine to
refuse every request to update it that does not come from its own window, its
browser page or its own automatic updates. A machine that only lets other
devices view it, or accepts nothing from the one that asks, refuses them too.
A request from another machine is judged by what the groups they share are
allowed.

### Build with browser support

Release archives include the browser bundle. For a source build, run these
commands from the repository root:

```sh
rustup target add wasm32-unknown-unknown
# The CLI must match the wasm-bindgen version locked in Cargo.lock.
cargo install wasm-bindgen-cli --locked --version "$(sed -n '/^name = "wasm-bindgen"$/{n;s/^version = "\(.*\)"$/\1/p;q;}' Cargo.lock)"
crates/web/build.sh
cargo build -p tcode-headless --release --features web
```

The script uses `wasm-opt` 110 or newer when available. With an older version
it keeps the unoptimized bundle to preserve the WebAssembly table exports.
Build the bundle first so the `web` Cargo feature can embed the files from
`crates/web/dist` in `target/release/tcode-headless`.

Without `web`, the browser listener answers static requests with 404 while
native devices still pair and connect over Traverse. The browser runs the same
shell as the desktop app; it lays itself out as a desktop does: the compact stack belongs to the iOS
and Android builds, so a browser tab gets the desktop split however narrow it
is, a phone's browser included.

## Open a machine

A device's window keeps a link to every machine it has saved, except one hidden
on this device or one that accepts nothing from the groups it is known
through. Each machine's projects and threads are its own, never merged.
Choosing a group or a machine changes what is listed and closes no link; see
[Machines side by side](#machines-side-by-side).

### From another desktop

1. Open **Machines** on this device — the sidebar entry under the search field.
2. Choose **Add…** and paste the machine's invitation link (`tcode://pair?…`)
   under **Invitation link**. Tcode says what the link does and names the
   button after it: a group's invitation joins this machine to the group
   (**Join «‹group›»**), an invitation to one machine links the two machines
   (**Connect the two machines**), and a space link pairs this window at once.
   When the machine admits this one, the window returns to the threads and
   chooses the group or the machine that was added. A failure is shown under
   the field. When nothing found the machine, the page also asks for its IP
   address (see [When nothing finds the
   machine](#when-nothing-finds-the-machine)).
3. Choose a group on **Machines** to return to the threads with its machines
   listed, or **⋯ → Open** on a machine for that machine.

You can also pair from the desktop executable. Replace the link with the
machine's current invitation:

```sh
tcode --pair 'tcode://pair?v=3&id=…&secret=…&relay=…&port=47420'
```

This saves the machine in this device's `hosts.json` and prints its machine
id. Replace `MACHINE_ID` below with the printed id:

```sh
tcode --connect MACHINE_ID
```

`--connect` accepts a saved machine id, not an address. Use the same device
data directory for `--pair` and `--connect`.

### From a phone or tablet

1. Install the Android debug APK or re-sign and install the unsigned iOS IPA.
2. With no machine yet, the app opens on an empty threads list, **No machines
   in this window**, with **Add a machine** and **Machines**; later, the
   **Machines** button in the threads list's top bar opens **Machines**, or,
   once there is more than one group or machine to choose from, the list under
   the page's title ends with **Add or manage…**. On **Add a machine** choose
   **Scan a QR code** and point the camera at the invitation on the machine, or
   paste the link under **Invitation link**. Allow camera access when the
   system asks. A phone is only ever a device: the group's invitation brings it
   into the group, an invitation to one machine pairs it with that machine.
   Native QR scanning uses AVFoundation on iOS and CameraX/ML Kit on Android;
   a simulator's permission and cancel flows do not prove that real camera
   recognition works.
3. A scanned or pasted invitation pairs and connects in one step: the page
   shows **Connecting to the machine…** and then returns to the threads with
   the group or the machine chosen. A failure is shown under the field; when
   nothing found the machine it asks for the machine's IP address there.
4. Open a thread from the list, or use **+** to start one; with several
   machines, **+** lists each machine's quick thread and projects under its
   name. Read replies, send or queue a message, steer a running turn, stop it,
   and answer approvals — the same views the desktop shows, laid out for the
   width.
   The **+** at the left of the message field opens **Photo library**, the
   system picker (PHPicker on iOS, the photo picker on Android 13 and later,
   the document picker below that). Images are fitted on the device before
   they leave it: no longer than 2048 pixels on either side, HEIC converted to
   JPEG, then stored in the thread's attachments directory on the machine.
   Over a LAN there is no further limit. Across the internet the device
   applies **Transfer limit over the internet** from its own settings
   (2 MB unless changed): a larger image asks before going over a direct
   path or through a relay. A relay whose manifest declares it `unmetered`
   is not asked about; see [Traverse](#traverse).
5. **Settings** is the full settings page, not a reduced copy. **Back** from a
   thread returns to the threads list; neither it nor opening **Machines**
   closes a connection. The app reopens on the thread it last showed, on that
   thread's machine, while the device still has the machine saved.

A tablet wide enough for the split gets the split, and rotating it back to
portrait returns to the stack with the same thread and draft. A desktop window
never enters the stack, however narrow it is.

### From a browser

The page is the window of the machine that serves it. That machine is **This
machine** in it, with the groups the machine is in, their other machines, its
direct links and its shared spaces, as in a desktop's own window. Several
people can have the page open at once, and each of them is at the machine.

The browser client is for direct access: a tab on the machine itself, or on
its LAN when you bind the listener there. The page does not use Traverse and
has no relay; to reach the machine from elsewhere, use the native app. The
other machines are reached over Traverse by the machine that serves the page,
which passes their connections on to the tab.

1. Open the `Browser:` link printed by `tcode-headless`. By default the page is
   served on `http://127.0.0.1:47420/`, reachable only from the machine. To
   use it from another device on the LAN, start with an explicit bind such as
   `--browser-listen 0.0.0.0:47420` and open
   `http://<machine LAN address>:47420/`. `serve` refuses that bind until a
   password exists (`--password`, `TCODE_PASSWORD` or `set-password`), so a
   LAN never sees the first-open setup page.
2. On first open, set a password with at least eight characters and confirm it.
   Later visits without a saved token show **Log in**. A successful login saves
   a browser token and opens Threads; a valid stored token skips the form.
3. A rejected or revoked token returns to the login form. Five wrong passwords
   lock browser login for five minutes. Native pairing is unaffected by this
   lockout.
4. **Settings → Remote** and **Settings → Machine group** are the machine's own
   here, as in a desktop's window: they set what the machine accepts and create
   invitations. Phones and other desktops always pair with an invitation, never
   with the browser password. The device list includes every browser logged in
   to this machine (browser · operating system, **LAN** while its tab is
   connected). **Remove** on a browser invalidates its token and closes its
   socket; that tab returns to the login form.
5. **Machines** is the machine's own as well: it lists the machine's groups and
   everything the machine is paired with, and **Add…** pairs the machine with
   another or joins a group. To the other machines, whatever is done from the
   page comes from the serving machine's window, one device however many tabs
   are open. The page always uses the wide layout, however narrow the tab.

The machine keeps what it is paired with in its own `hosts.json`, so a machine
added or removed in one tab is added or removed in all of them. The browser
stores its login in this origin's `localStorage` under `tcode.hosts` and
`tcode.last_host`, its device id under `tcode.device_id`, the last machine
opened under `tcode.last_machine` and pending writes under
`tcode.outbox.<machine id>`. Hidden machines and the choice in the threads list
belong to the browser. Clearing site data means you must log in with the
password again. The page
and the listener ship together: the page's first message carries the same
version native devices send, and a listener that page is too old or too new
for says which side to update until the page is reloaded from the running
`tcode-headless`. The page is
plain HTTP and its WebSocket is `ws://`; anyone who can capture that LAN
traffic can read the password, the token and the work. If you put a TLS
proxy or tunnel in front of it, that is your own setup: the WebSocket follows
the page's scheme, so `https://` pages use `wss://`.

### Machines side by side

A window keeps a link to this machine, on a desktop or a browser page, and to
every saved machine ([`Device::linked`](../crates/ui/src/workspace.rs)), except:

- a machine hidden on this device;
- a machine known only through groups that accepts nothing from any of them;
- a machine this device was paired with that answered that it accepts nothing.
  It is asked again when what is saved about it changes, when it is chosen on
  **Machines**, and at the next launch.

What the threads list shows is chosen separately
([`ScopeView`](../crates/ui/src/scope.rs)):

- The name at the top of the list opens the choices: **All groups**, each
  group, each directly connected machine and each shared space. It is there
  once there are two or more. **Add or manage…** opens **Machines**.
- Below it is a row of the machines in that choice, one square each, with
  **All machines** first. Choosing a square lists that machine alone. A mark on
  a square says a thread there waits for you. This machine is at the right
  end, and is listed in every choice, also in a group it is not in. With one
  machine there is no row.

The device remembers both. Changing them closes no link and no open thread. A
message sent while a group is chosen carries that group to the machines in it
(see [What a turn reaches](#what-a-turn-reaches)). Creating or joining a group
chooses it.

Opening a thread or a project on a machine the list does not show changes the
choice to one that shows it. A link to a machine that accepts nothing from the
group opens nothing and says **‹machine› accepts nothing, so it
can't be opened from here**.

**Hide here**, in a machine's **⋯** menu on **Machines**, hides it on this
device only: its link and open threads close here, and it leaves the list,
while its row on **Machines** stays with **Hidden here**. Nothing changes on
the machine or on other devices. **Show here** brings it back, and so does
pairing with it again. A link to one of its threads says **‹machine› is hidden
on this device**.

A project link (`tcode-project://<id>@<machine_id>`) to a machine the window
does not show opens that machine and then starts a thread in the project; if
the project is not there, it says **The linked project isn't on that
machine.**

**Machines** lists this machine, then each group with its machines, the
machines under **Directly connected** and those under **Shared spaces**.
Clicking a group's heading chooses it. A machine in several groups is listed
under each.

With one machine listed the sidebar has no machine headings. With more, the
**Group by project** layout gives each machine its own section under a heading
with its name and connection state; a click on the heading folds the section,
and the device remembers it. The flat list keeps one list in time order across
the machines shown. A heading's **⋯** menu starts a quick thread or a thread in
one of that machine's projects, adds a project, sorts the projects, and opens
**Machines** with **Manage machines**.

A machine that is offline, or reconnecting after a failure, empties only its
own section: its heading shows the state (in the flat list, above the
threads), and the other machines keep their rows. A machine that refuses this
device shows **Pair again** in its heading and on its **Machines** row; it
opens **Add a machine** for a new invitation.

A new thread starts on the machine of the project it is started from: a
project row's **+**, a project in a heading's menu, or a split beside the
current thread. Where nothing names a project — the flat list's **+**, a
phone's **+** — a window with several machines lists each machine's quick
thread and projects under the machine's name, and the command palette names
the machine in its new-thread entries. In such a window a thread's header
names its machine after the project (**‹project› · ‹machine›**), and a
mention of another machine's thread or project in the composer reads
**‹title› · ‹machine›** on its chip and in the **@** menu.

### Device preferences

Theme, language, whether the sidebar is collapsed, its layout, the device name
and the internet transfer limit belong to this device, not to a machine, and
stay the same whichever machines the window shows. A device that kept theme,
language or the sidebar settings on a machine before they were the device's
takes each one it has not set yet, once, from the first full-access machine it
opens (on a desktop, from **This machine**). The hidden machines, the group and
machine chosen, and the machines' order and folded sections are kept with these
preferences. Native apps keep these preferences in `mobile.json` next to
`hosts.json` in their own data directory; the browser keeps them in
`localStorage`. iOS seeds the device name from the device name, Android from
the device model; the name and operating system are sent to the machine when
pairing and connecting, and the machine's device list follows them.

## Traverse

A machine has a list of Traverse sources, each on or off: **Official**, always
first and only ever switched off, and any number of **Self-hosted** instances
by base URL. On the desktop it is in **Settings → Remote → More → Traverse**;
headless repeats `serve --traverse official|<url>`, or takes `--traverse off`
alone. The machine's relay list is the union of every enabled source's relays —
iroh picks its home relay among all of them by latency — and it publishes its
lookup record to every enabled source's pkarr URLs. Each source's manifest is
loaded and refreshed on its own: one that cannot be fetched is left out until
it arrives, without holding back the others. Devices need no Traverse setting:
the invitation lists every enabled source (no entry when only the official
service is on, `off` with none enabled; see [The invitation
link](pair-link.md)), and each saved machine keeps its own list, so one phone
can use an official-Traverse machine and a self-hosted one at the same time. A
device's own endpoint uses the relays and lookups of the instances its saved
machines publish to, and of a machine it is pairing with: a device whose
machines are all Off has no relay and contacts no service, and the official
manifest is loaded only while some machine uses the official service. Adding or
removing a machine applies this to the running endpoint.

While the endpoint runs, each enabled source's row there shows how it is
doing: a dot and a word for its manifest (**live** fetched by this run,
**cached** from an earlier run, **bundled** with Tcode, **failed** with none),
and a one-line summary such as `3 relays · best 42 ms (eu) · lookup ok`.
Opening it lists every relay with the latency the machine last measured (`—`
before it has), marks the home relay and shows why its connection fails if it
does, and gives each pkarr URL's lookup check: shortly after every publish and
every five minutes the machine reads its own record back from that URL, and
the check fails if the record is missing, names another relay or has not been
rewritten for longer than the republish interval. `tcode-headless serve`
prints the same summary, one `Traverse <source>: …` line per source, once the
sources settle and again whenever a manifest, home relay or lookup outcome
changes.

A Traverse instance describes itself with a JSON manifest: a list of relays
(`url`, optional `quic_port`, `region` and `unmetered`) and a list of pkarr
lookup URLs. A relay's traffic is taken to be metered unless its entry says
`"unmetered": true`: while a connection passes through a metered relay, the
device asks before it sends an attachment or downloads a file, an image or a
withheld record larger than its **Transfer limit over the internet**, and
asks nothing on a direct path or an unmetered relay. The official manifest
declares none of its relays unmetered. Everything else a connection carries
passes without asking.
Relay and pkarr URLs must be `https`. The machine builds its relay list from
the manifest and publishes a signed record of where it can be reached to
every pkarr URL in it; a device resolves the machine id through the same
pkarr URLs. Lookup is pkarr over HTTPS only; there is no DNS lookup. A
refreshed manifest is applied to the running endpoint: relays that
disappeared are removed, new ones added, lookup services rebuilt.

| Source | Machine | Devices | The service sees |
| --- | --- | --- | --- |
| **Official** (default) | Uses the manifest bundled with Tcode, refreshed from the repository. At the time of writing it lists n0's public relays (`*.relay.n0.iroh.link`, regions `na-east`, `na-west`, `eu`, `ap`, QUIC port 7842) and n0's pkarr relay (`https://dns.iroh.link/pkarr`). These are n0's infrastructure: n0 states that the public relays are rate-limited and offer no uptime guarantee, and that the lookup service is fine for production when its performance is acceptable. | A device with a machine on the official service uses the same relay list for its own home relay and the same lookup service to resolve machines. There is no device-side switch. | Relays see machine and device ids, the encrypted connection and its volume. The lookup service stores, per machine id, the machine's signed record: its relay URL only, republished every five minutes; direct addresses are filtered out before publication and are exchanged over the encrypted connection instead. Anyone who knows a machine id can read that record. Devices publish nothing. |
| **Self-hosted** | Fetches `<base>/relays.json` from your instance and uses its relays and pkarr store. With nothing cached yet, hosting waits for one fetch; if the instance is unreachable it starts anyway without that instance's relays and lookup — the LAN and the other enabled sources still work, and with no other source the invitation names no relay — and applies the manifest to the running endpoint once a background refresh (once an hour) fetches it. It never falls back to the official service. | A device takes the base URL from the invitation, fetches the same manifest, and adds that instance's relays and lookup to what its other machines brought. Until that manifest loads the device has no relay and no resolver for that instance, only the saved addresses and the LAN lookup. Its home relay is chosen among all of them; a device whose machines are all self-hosted never contacts the official service. | Your instance sees what the official one would. The official service is not used for this machine; it sees the device's end only if the device also has a machine on it. |
| **All off** | No relay and no lookup service: the endpoint publishes nothing beyond its LAN advertisement and dials nothing but direct addresses. The invitation names no relay (`Relay: none (LAN only)`). | The device finds the machine through the LAN lookup, or at the IP address typed when nothing found it, and dials the addresses it learned on later connections. This machine brings no relay to the device's endpoint; with no other machine on a service, the device has none. | Nothing about this machine. |

A device that connected successfully saves how it reached the machine —
the direct addresses that worked, newest first, up to 16, and the relay —
from the pairing connection on, so the next launch starts from what worked
last. On the same network a machine whose address changed is found again
without any service; see [Finding the machine again](#finding-the-machine-again).

### Offline, unreachable or rate-limited

- **The manifest cannot be fetched.** The official mode keeps the cached copy
  (`traverse-manifest-official.json` in the data directory) or the bundled one;
  a manifest is fetched again once the copy in effect is an hour old, and a
  failed fetch is tried again an hour later, so an offline machine does not
  pay a network timeout on every check. A bundled manifest newer than the cache wins. A
  self-hosted machine keeps its cached copy; with no cache it hosts without
  a relay until the manifest arrives, see the table.
- **No route to a relay.** The machine still hosts; the invitation names no
  relay, and devices on the same network connect directly.
- **A relay is rate-limited or refuses a connection.** Connections fall back
  to whatever path remains: a direct path if one exists, another relay from
  the manifest otherwise. Tcode does not show a separate error for this; the
  connection banner shows **Reconnecting** with the failure reason until a path
  works. A self-hosted instance is the way out of another operator's limits.
- **The lookup record is stale or missing.** A device keeps dialling the relay
  and addresses it saved from the last connection, so a machine that has not
  moved is still reachable without the lookup.

### Self-hosting Traverse

`tcode-traverse` is one binary that is a complete Traverse instance: an iroh
relay with QUIC address discovery on UDP 7842, a pkarr store for machine
lookup, and the `relays.json` manifest a machine reads. It is the same server
for any operator. Releases publish it as
`tcode-traverse-<version>-<platform>-<arch>` archives next to `tcode-headless`.
Configuration, TLS modes (Let's Encrypt, manual, reloading, or plain HTTP
behind your own proxy), the pkarr store limits, metrics, the optional region
lock and a Docker build are in the
[server README](../crates/traverse-server/README.md).

Point a machine at it with **Add self-hosted Traverse** and the base URL on
the desktop, or `tcode-headless serve --traverse https://traverse.example.org`.
The official source stays on unless you switch it off (headless: list
`--traverse official` too to keep it), so a machine can publish to both.
Nothing is configured on devices; they take the URL from the invitation.

## Remote Preview routing

Windows, Linux and Android embedded previews use their machine's network for
all HTTP and HTTPS traffic. `http://localhost:5173/app` opens the dev server on
the machine, even when it listens only on loopback. The URL stays unchanged in
the address bar, redirects, scripts and `preview_status`. No dev-server port
needs to be exposed. The dev-server picks list the machine's own listeners,
not this device's, and a pick opens through the same routing.
Open-in-system-browser still opens on this device and cannot use the embedded
preview's routing.

Preview traffic rides the attachment's own Traverse connection: each browser
connection becomes one tunnel that names its `host:port`, and the machine
dials that address the way any local program would. There is no separate proxy
port, no proxy credential and nothing to configure in Settings; the
paired, end-to-end encrypted connection is the authority. Plain HTTP is
forwarded; HTTPS stays an opaque tunnel with certificate validation performed
by the client webview, without TLS interception. The machine connects directly
to destinations; OS routing and global TUNs apply. Tcode does not read
upstream-proxy environment variables or system proxy settings.

One attachment holds at most 56 tunnels at once. Dialling a destination times
out after 10 seconds; a tunnel stays open while both ends hold it. Revoking a
device or closing the machine to it closes its connection and every tunnel on
it; while the attachment is reconnecting, opening a tunnel fails at once, and
after it reconnects new tunnels use the new connection. Connection logs contain
the destination host and port, never request bodies. For headless diagnostics
use `RUST_LOG=tcode_traverse=info`.

Android requires WebView's `PROXY_OVERRIDE` capability. It removes implicit
localhost bypasses, waits for the override before navigation, and clears it when
the attachment's views are destroyed. The override is process-wide, so embedded
preview views belong to one attachment.

macOS and iOS attached Preview use per-port forwarding for HTTP(S) loopback
URLs: `localhost`, IPv4 loopback addresses and `::1`. WebKit applies a website
store's proxy configuration to public destinations but bypasses destinations on
the viewing device's own interfaces, so a proxy cannot keep loopback on the
machine. The requested host and port are sent unchanged in the tunnel's opening
line. The viewing device allocates its own loopback port, so a viewer service at
the remote port cannot collide with it. `localhost` reserves both IPv4 and IPv6
listeners at that port. Numeric loopback URLs need that same address to be
bindable on the viewing device; unassigned
addresses such as `127.0.0.2` can report an allocation error. Tcode does not
add loopback aliases to the OS. No OS DNS, hosts file or proxy settings are
changed. Public/LAN destinations are **direct from the viewer**, as the Preview
note explains; this is a remote dev server workflow, not arbitrary remote
browsing.

Each browser slot owns its forwarding table and a separate nonpersistent WebKit
website store. Relative assets and WebSockets derived from the page's actual
location use the same forwarded port. Top-level loopback links/redirects pass
through the same mapper, including redirects to another port. The native request
is retained when changing its URL; HTTP bodies, site authorization, WebSocket
frames and TLS records are not interpreted by the forwarding transport. Closing
the preview or changing attachment drops listeners and accepted tunnels; merely
hiding a retained preview keeps them alive. A new attachment receives new routes
and a fresh store.

The address bar, copy and stored URL retain logical remote intent. Native
back/forward/reload reuse the live mappings. `preview_status.url` and
`preview_wait_for` use the logical remote URL; `actual_url` is added when it
differs. `preview_evaluate`, page scripts and `window.location` see the
**actual local URL**. Open externally uses that live mapped URL and stops
working when the owning slot closes. Without a suitable live route, it reports
that Preview must open the page first, rather than opening the viewer's
unrelated original-port service.

Mapping preserves the requested hostname but changes its port. The HTTP Host
header and browser Origin therefore contain the viewing port. HTTPS retains the
hostname/SNI and normal WebKit certificate validation; a development certificate
must already be trusted and cover that hostname. Port-sensitive host/origin
allowlists, CORS, CSP and OAuth callbacks can need app configuration. Cookies are
not isolated by port, which is why attached slots use separate website stores.
There is no blanket certificate bypass or credential injection into site auth.

Absolute subresource URLs, hardcoded API/HMR ports and worker-owned endpoints are
not automatically rewritten. Configure them to derive their endpoint from the
actual page location or an explicitly resolved live forward; entering an
additional page URL creates its mapping but does not rewrite application code.
Navigation, transport and authentication failures use Preview's existing error
surface and automation errors. Local macOS Preview retains ordinary direct
networking and its existing store.

Windows uses WebView2's proxy configuration with implicit loopback bypass
disabled; Linux gives WebKitGTK's ephemeral context a custom proxy with no
ignored hosts; Android uses the WebView proxy override. All three point the
engine at
an attachment-owned loopback HTTP proxy that speaks `CONNECT host:port` and
absolute-form requests. The proxy opens one tunnel per browser connection,
rewrites an absolute-form request line to origin form, drops its own
hop-by-hop headers and copies everything else verbatim, WebSocket upgrades
included. It serves one request per connection and answers ambiguous
framing (chunked plus `Content-Length`, unknown transfer codings, origin-form
requests) with `400`. Unsupported proxy facilities fail closed; there is no
direct-network fallback. Closing the attachment cancels the listener and
active connections. macOS and iOS keep their per-browser URL mapping over the
same tunnels.

When the main connection reconnects and its saved addresses change, existing
Preview browsers follow the new connection: their local proxy/forwarding ports,
URLs, history and website stores survive, connections made over the old
connection end, and new ones use the replacement. Tcode does not replay
interrupted requests or reload pages automatically: use the existing Reload
action if a page was interrupted. Another machine cannot retarget an existing
attachment's Preview.

The browser client cannot override its browser's proxy.

## Open in Zed on a machine

On the desktop, **Open in Zed over Tcode (remote)** on a thread on another
machine, or on one of its paths, opens it with Zed's own SSH remote
development, carried by the desktop's existing connection to the machine: the
machine needs no SSH server and no open port, and Zed installs and runs its
remote server there as it does over any SSH connection. A space member sees
the entry only when the space's policy allows the editor.

The machine runs an SSH server inside Tcode for each such connection. It
accepts the device without a password or key, because the connection is
already the paired device's; commands run through the user's shell in the
home directory (`$SHELL -c`; on Windows `%COMSPEC%`, normally cmd.exe, with
`/c`, as Win32-OpenSSH does), SFTP is served, and port, X11 and agent
forwarding are refused. Its host key lives in the machine's data directory.

The entry first shows what it does; opening from there agrees to Tcode adding
one `ssh_connections` entry per paired machine to Zed's `settings.json`,
keeping everything else in the file, and **Don't show this again** skips the
note on this device from then on. The entries point Zed's ssh at `ssh/config`
in Tcode's data directory, whose `tcode-<id>` hosts run `tcode ssh-proxy`, so
plain `ssh` never sees them. Each connection counts towards the 56 tunnels of
an attachment but is not closed when idle.

The proxy hands its bytes to the running Tcode, which admits a Zed only
within a minute of Open in Zed for that machine; that Zed then keeps the
machine until it quits. The proxy must be started by `ssh`, itself started
directly by Zed's main process, which Tcode identifies by its code signature
on macOS and Windows and by its installation on Linux. On macOS and Linux the
ssh must also be Zed's ControlMaster connection (`-o ControlMaster=yes`), so
ssh commands typed into Zed's terminal or run by its tasks are refused unless
they imitate it; on Windows, where Zed opens a connection per command and
its commands carry nothing distinctive, anything Zed starts as ssh directly
is admitted (a shell in its terminal is not ssh, so its commands are
refused). Anything refused gets a one-line reason that Zed shows. None of
this stands between a user and their own programs: any program running as
the same user could imitate Zed. On Windows the pipe's name includes the
user's SID, and the proxy refuses a pipe served by another user.

Zed's `ssh://` links name the folder by the link's path, which a Windows
machine's Zed server cannot resolve as a drive path, so on a Windows machine
Tcode opens only folders inside the home of the account Tcode runs as there,
as `~/...`. The machine tells every device and space member attached to it
where that home is. Zed from Flatpak cannot use this: its ssh runs inside the sandbox,
where Tcode's executable cannot run.

## Security

### What is encrypted, and what a relay sees

Every native connection is a QUIC connection between the device key and the
machine key, encrypted end to end. A relay forwards packets between two ids;
it sees the ids, timing and volume, not the content. A direct connection on
your LAN is encrypted the same way. Traverse is never part of authentication:
the machine accepts a connection only from a device id on its allow list, and
answers anything else with `unpaired` and closes it.

The lookup service holds a public, signed record per machine: the machine's
relay URL, never its IP addresses. It tells anyone who knows the machine id
which relay reaches it; it does not let them connect, because the machine
refuses unpaired devices. On the local network the machine's DNS-SD
advertisement likewise tells anyone on the LAN its machine id, name and UDP
port, and nothing more: a connection still needs a paired device key.

The browser client is different: it is plain HTTP on the machine's own
listener, protected by the password and a bearer token. Keep it on loopback or
a trusted LAN.

### Keys and files

The machine's `traverse.json` holds its secret key, its name, the allow list
(device id, name, operating system, first-connection time, whether it is paired
with this machine and the groups it is in), what the machine accepts by
default, its spaces, and for each group its machines and devices and the
machine's choice for it. `remote.json` holds the browser side: the id and name
browsers record this machine under, the password hash (randomly salted
PBKDF2-HMAC-SHA256, 600,000 iterations) and one record per logged-in browser
with its token hash. The password and the raw tokens are never stored, and
nothing in `remote.json` is part of the machine's identity. A headless machine
upgraded from the previous transport therefore gets a new machine id the first
time it starts — the old `remote.json` seed is not adopted — and every device
pairs again with a new invitation; the browser password and browser logins are
kept.

A device's `device.json` holds its secret key, name and platform. `hosts.json`
holds the machines it paired with: id, name, Traverse URL, relay, direct
addresses, last connection time and groups — routing hints, not credentials.
Pending writes are in `outbox-<hex of machine id>.json`. Phone records are in
the app's private data directory; Android uses its `filesDir`.

On Unix, Tcode writes these files with mode `0600`. That is a filesystem
permission, not encryption. **A stolen `device.json` is that device's access:**
whoever holds the key can connect to every machine that lists the device until
the device is removed: once from each group it is in, and on each machine it is
paired with. **A stolen `traverse.json` is the machine's identity:** its holder
can run a machine that paired devices would trust and admit devices into every
group the machine is in. There are no per-device project permissions; a paired
device operates the machine as its own window does, including Preview tunnels
to the machine's loopback and network, except for what only the machine itself
changes, and unless the machine only lets it view or accepts nothing from it
(see [What a machine allows](#what-a-machine-allows)).

### Between the machines of a group

The machines of a group trust each other. A thread on one member can read and
operate the threads and projects of another and start threads there, under the
accounts, Harnesses and permissions of that machine, as far as that machine's
**Threads on other machines can** lets the group; it is **Everything** at
first, which lets it do there what that machine's own threads may. The setting
limits what is asked directly: a thread started on a machine then runs as that
machine's own thread does (see [Use another machine from a
thread](#use-another-machine-from-a-thread)). A message from another machine is
never the user's consent, and a space member's turn reaches no other machine.

A machine in two groups does not show either group the other, and a turn
started from one does not use the other's machines. That separation orders what
is shown and offered. It is no defence against someone who can operate the
machine in both, or an agent with a shell there (see [What a turn
reaches](#what-a-turn-reaches)).

A project moved in is code and history written to the disk of the receiving
machine, at a path the sending machine chose, within what the receiver
checks: the path must be absolute there, absent or empty and not inside one of
its projects, and the receiver takes a project only while **Accept projects
moved here** is on for the group the move comes through. A repository's
hooks and its settings other than where its remotes are and which remote
branch each local branch follows stay behind.

Requests between machines are authenticated by the machines' keys over the same
encrypted transport as a device's, and a machine refuses them from anything
that is not a current member of the group the request names. Removing a machine
from the group, or its leaving, reaches a member that is offline only when it
next syncs, as for a device: until then it still counts the machine as a
member. **View** on a machine limits devices there and leaves what threads on
other machines may do to its own setting; accepting nothing closes the machine
to both.

### Revocation

A device paired with one machine is removed on that machine: **Settings →
Remote → Connected to this machine only → Remove**, in its own window or its
browser page. The device is taken off the allow list and saved, its live
connections are closed at once, and a new connection from it is refused from
that moment. The device shows **Access rejected · Pair again** and stops
retrying. Pairing it again needs a new invitation.

A device of a group is removed from it with **Remove everywhere** in **Settings
→ Machine group** on any member; see [Remove and leave](#remove-and-leave). A
device that is also paired with one machine keeps that pairing and has to be
removed on that machine as well.

A browser logged in to a headless machine is listed with the native devices
in the logged-in browser's **Settings → Remote**; **Remove** there
invalidates its token and closes its socket at the next message or
keep-alive, and that tab returns to the login form. Native devices do not
list browsers; `set-password --revoke-tokens` on the stopped host removes
them all.

**⋯ → Remove** on a paired machine under **Machines** only forgets that
device's record; it does not withdraw anything on the machine. On a machine of
a group it removes the machine from the group, and on a linked machine it ends
the link for both.

There is no `tcode-headless` remove subcommand. To remove a device without a
paired client or the browser, stop `tcode-headless`, back up `traverse.json`,
remove the matching entry from its `devices` array, preserve its permissions,
and restart. A device of a group is admitted again from the group's record;
remove it from the group on another member. Do not edit that file while Tcode
is running: it holds the allow list in memory and writes it back.

## Troubleshooting

| Symptom | Action |
| --- | --- |
| **That is not a Tcode invitation link** | The pasted text is not a complete `tcode://pair?v=3&…` link (see [The invitation link](pair-link.md)). A link from an older Tcode is not accepted either. Copy the link again from the machine or scan the QR. |
| **The machine rejected this invitation** | The invitation expired (five minutes), was already used, was revoked or replaced by a newer one, or five wrong secrets invalidated it. Create a new invitation; each one admits one device or machine. |
| **This machine is not accepting new devices** | The machine runs an earlier Tcode, whose **Accept new devices** is off. Turn it on there, or update Tcode on it. |
| Pairing asks for **Machine's IP address** | The dial found no path to the machine: not through its relay, its Traverse lookup or the LAN lookup. The invitation is still valid. Check that Tcode is running, that the two are on the same network or the machine has a relay (`Relay:` in the `serve` output), and that the machine's UDP port is not blocked on the LAN; then type the machine's IP address in that field (see [When nothing finds the machine](#when-nothing-finds-the-machine)). |
| **Reconnecting to ‹machine›… (attempt N)** stays up | The device keeps trying the saved relay and addresses with growing delays, and on every attempt looks for the machine on its own network (see [Finding the machine again](#finding-the-machine-again)). If the machine moved to another network with Traverse off and the device did not move with it, pair again with a new invitation. Direct paths need UDP between the two ends; a relayed connection reaches the relay over HTTPS (TCP), so it still works where UDP is blocked, as long as the machine publishes to a relay. |
| **Access rejected · Pair again** | The machine no longer lists this device (removed, or the machine's data directory was replaced). Pair again with a new invitation if access is intended. |
| **This machine runs Tcode 0.5.9 or older · Update Tcode on the machine by hand** | The machine predates 0.6.0, the first version that connects across versions. Update it on the machine itself. |
| **This machine runs Tcode ‹version›, too old for this app · Update Tcode on the machine** | The machine is older than the oldest version this app still talks to. |
| **This machine runs Tcode ‹version›, too new for this app · Update this app** | This app is older than the oldest version the machine still talks to. |
| **‹machine› runs a newer Tcode than this app, and part of what it sent cannot be shown here** | The machine is newer and sent something this app does not know. The rest keeps working; update this app to see all of it. |
| **Connected … · Relay** when both are on the same LAN | Hole punching has not found a direct path yet, or the LAN blocks UDP between the two. The path can switch to **LAN** or **Tunnel** while connected; the machine's fixed UDP port (`47420`) allowed through its firewall helps. |
| `tcode-headless pair` says there is no valid invitation | The last one was used or expired, or `serve` is not running. Create a new invitation from the logged-in browser's **Settings → Remote**, or restart `serve`. |
| A self-hosted machine hosts with `Relay: none (LAN only)` | The instance's `relays.json` could not be fetched and nothing is cached; the machine is reachable on the LAN only until a background refresh (once an hour) gets the manifest. Check the URL, the instance and its certificate; Tcode does not fall back to the official service. |
| Browser password is wrong or forgotten | After five wrong attempts, wait five minutes. To reset it, stop the host and use `set-password`; add `--revoke-tokens` if logged-in browsers should lose access. |
| Browser page unreachable from another device | The listener binds `127.0.0.1:47420` by default. Start `serve --browser-listen 0.0.0.0:47420` and open the machine's LAN address; `serve` refuses that bind until a password is set. |
| Browser says the machine is too old or too new for this app | The page in the tab is from another build than the running `tcode-headless`. Reload the page. |
| Browser shows 404 | Use a `tcode-headless` build with `web`. The desktop app and builds without the bundle do not serve the browser app. |
| Preview cannot load a dev server | Check that the dev server runs on the machine, the device is still paired, and its WebView supports proxy routing. Use `localhost` for a machine-loopback server. If a request was interrupted by a network move, wait for the main connection to recover and use Reload. |
| A machine reads **Accepts nothing**, or **Accepts nothing · Change that on that machine itself** | That machine accepts nothing from the groups this device knows it through. The device is still paired. In that machine's own window or its browser page, turn on **Other devices and machines can connect** in **Settings → Remote**, or choose **Follow default** or **Custom…** for the group in **Settings → Machine group**; no other device can. |
| **View only** beside a machine, and its composer reads **‹machine› only lets other devices view.** | You can read that machine and change nothing. Set **People on them can** to **Operate** in **Settings → Remote** in that machine's own window or its browser page, or its choice for the group in **Settings → Machine group**. Its own window, a space member and a headless machine's browser login are not affected. |
| A machine of the group is missing from a device's list | Another group or machine is chosen at the top of the list, the machine is hidden on this device (**Hidden here** on **Machines**), or it accepts nothing from the group (**Accepts nothing**). **Machines** and **Settings → Machine group** list it in every case. |
| A thread card reads **Cannot be reached** | The machine the thread was started on did not answer, and the thread was running when it was last heard from; it may still be running. A cancel, interrupt or settle waits (**Will be cancelled when ‹machine› is back**) and is sent when the machine can be reached. **Its machine left the group** means the machine is no longer a member. |
| A thread is not offered the tools to use another machine, or the other machine refuses it | Check that this machine is in a group or has a direct link and that **Let threads use tcode_control** and **Let threads use the other machines of the group** are on in **Settings → Control**. The refusal says which setting on the other machine refused it; change **Threads on other machines can** in **Settings → Remote** there, or that machine's choice for the group. **«‹id›» is not a machine this thread can use** means the turn was started from a group that machine is not in; send the message with the right group, or **All groups**, chosen. |
| A move stays paused | The line says why. **‹machine› cannot be reached; the move continues when it can**, **‹machine› no longer accepts projects; the move continues once it does** and **This machine reaches no group now; the move continues when it does** continue by themselves, trying again up to every two minutes; **Try again** retries at once. **Paused: ‹machine› runs a different Tcode version**, **Paused: ‹machine› is no longer in this machine's group** and **Paused: ‹reason›** wait: fix the cause and press **Try again** in **Show move…**, or **Cancel move**. The project stays read-only meanwhile. |
| A project's composer reads **This project is moving to ‹machine›.** | The project is moving and stays read-only until the move ends or is cancelled. **Show move…** in the project's menu opens it. If it reads **‹machine› was told to finish and has not answered**, wait for the machine, or use **Continue here anyway** knowing the project may then exist on both. |
| **Move to machine…** lists a machine that cannot be chosen | The dialog gives the reason under it. On that machine, in **Settings → Remote** or its choice for the group in **Settings → Machine group**, turn on **Accept projects moved here**, or accept connections. A machine on a Tcode too old to say whether it accepts projects is not listed. Under **Cannot move now** the dialog names anything else in the way. |

**Syncing… / 同步中** means the workspace is waiting for its baseline: applied
Index and Settings snapshots, plus SessionStatus and SessionEvents for the
selected thread. A newly opened machine shows neutral loading rows until
these arrive; it never labels an unknown list as empty. Cached lists and thread
content remain visible during reconnect, with Syncing until replay completes.

The Index snapshot carries every project and the threads that are not settled,
with what they started. A settled thread, and what it started, is not in it:
each project's count of settled threads is, and a **Settled** shelf reads its
threads from the machine as it shows them, ten when it opens and twenty-five
more for each **Show more**. Opening a thread that is not in the snapshot
reads that thread and what it started. The command palette and the composer's
`@` menu ask the machine for the settled threads a title names. After a
reconnect the open shelves and open threads are read again; what they held is
shown meanwhile.
**Reconnecting · attempt N** appears immediately when a connection is lost,
with its failure reason. Retry delays grow exponentially from one to thirty
seconds with ±20% jitter (and a final 30 s cap). Only a connection stable for
at least 30 s resets backoff; a quick handshake followed by another disconnect
does not. A network change reported by the device ends the current wait
early and tries again at once.

A connection attempt ends when iroh ends it: when its lookups find nothing
reachable, or when the handshake goes silent for the idle limit below. Once
connected, both ends keep the connection alive with QUIC keep-alives every 10
seconds and drop it after 30 seconds without a packet; that is what notices a
dead native link. A browser page cannot see WebSocket pings: the listener
pings every 10 seconds and ends a socket that leaves two unanswered, and the
page sends an application ping after 15 seconds of silence and reconnects if
nothing answers within 20 seconds. Browser timers may be delayed in
background tabs, and making the page visible or coming online wakes
reconnection.

Native foreground cancels pending backoff. When the app goes to the
background its link is parked: the connection closes and nothing dials or
backs off until the app returns, since that return reconnects outright anyway
and replays subscriptions from applied cursors. Foreground and Active from the
same return reconnect once. A change of the device's own addresses, as iroh's
network monitor sees it, cuts a pending backoff short; a live connection
follows the change on its own, since iroh moves its paths. Android has no such
monitor for native code: there the system's default-network callback (another
network, a change of transport, validation or addresses, not a signal-strength
update) and a resume that finds a different network than the callback last
reported, and on iOS every return to the foreground, also tell the device
endpoint to rebind its paths.

Outgoing commands and queries are bounded to 256 lines and 8 MiB per attachment,
including lines held for retry. A full queue rejects the new line with
`queue_full` (QueueFull) and logs the error; older lines are retained. Subscription
updates coalesce by topic outside those slots.

A disconnected device keeps cached thread content for reading; unvisited
threads may have only cached list information. Queries need a live connection,
while retained writes follow the [outbox policy](#weak-networks) and remain
pending until acknowledged. Subscriptions resume after reconnecting. Temporary
network failures keep retrying, and so does a machine that accepts nothing from
this device. A machine that refuses the device stops at **Offline** with **Pair
again**; protocol mismatches stop with **Update the app**.

## Limits

- Each device selects its own thread independently. Navigating on your phone
  does not change the thread selected on another desktop. Actions still operate
  on the same machine's projects and threads; selection independence is not
  access isolation.
- A device's terminal scrollback is the machine's retained ring, capped at
  **1000 rows**. Older output is gone from the machine too, so no device can
  scroll further back than that. During a large output burst the visible screen
  keeps updating, while scrollback catches up after scrolling has stopped for
  100 ms. This avoids repeatedly sending the whole retained ring between PTY reads.
- Android and iOS have an embedded preview with history, JavaScript automation,
  navigation errors and visible-page PNG capture.
- The browser client has no Preview tab. It already reaches the machine by
  address, so start the dev server listening on the LAN (for example
  `npm run dev -- --host`) and open `http://<machine-ip>:<port>/` in a new
  browser tab. The agent's preview tools are answered by a native client
  attached to the same machine.
- Phones, tablets and browsers do not run providers, terminals or project files
  locally; the machine does. Every product view is present on them — threads,
  chat, approvals, the terminal, diff, plan, preview (except in the browser),
  search, import and export — and what differs is which *operations* the device
  can perform. A native file
  dialog, an embedded preview browser, macOS permission grants, dictation and
  "open in editor" need a capability the device either has or does not; where it
  does not, the view says which machine can do it and offers what it can (open
  externally, copy, type the value). Prepare projects and provider installations
  on the machine.
- One machine holds at most 64 open streams per device connection, of which
  56 may be Preview tunnels or editor connections; a device that opens more is
  refused with **too many tunnels** until one closes.
- One line of the protocol carries at most 16 MiB, and no line ends a
  connection for being longer. A reply that would be longer fails its request
  with `reply_too_large`; a session record that would be longer arrives as a
  placeholder and is read on its own (see [History replay
  limits](#history-replay-limits)); any other update that would be longer
  arrives as a notice that it was too large to send. Files, images and
  withheld records travel on streams of their own, eight at a time for the
  whole machine, with no limit on their size.
- A machine holds at most 32 MiB of replies and 32 MiB or 1024 lines of
  updates for a device that is not reading them. A reply past that fails its
  request with `replies_waiting`. Updates past that are given up and the
  device subscribes again from where it had read to, on the same connection;
  a device older than protocol 48 is disconnected instead and does the same
  after it reconnects.
- The Android arm64 APK is signed with the project's release key, so each
  release installs over the previous one. Android rejects an update signed with
  a different key: uninstall first when switching between a release and a
  local build, or from a release older than the key. To sign a local release
  build with the same key, export `TCODE_ANDROID_KEYSTORE` (path to the
  keystore), `TCODE_ANDROID_KEYSTORE_PASSWORD`, `TCODE_ANDROID_KEY_ALIAS` and
  `TCODE_ANDROID_KEY_PASSWORD` before running `crates/android/host/build.sh
  --release`; with none of them set, Gradle's per-machine debug keystore signs
  the build. The iOS IPA is unsigned: re-sign it with your own Apple ID, or
  install it with a sideloading tool such as AltStore or Sideloadly. For
  Android, enable USB debugging and authorize your computer, then replace
  `VERSION` with the downloaded release version:

  ```sh
  adb install -r tcode-VERSION-android-arm64.apk
  ```

## History replay limits

Opening a conversation subscribes to its latest 400 event records, from the
start of the turn the earliest of them is in. A session
snapshot includes the absolute `from` offset and `total` record count; the client
can request older records with `SessionHistoryPage { session_id, before, limit }`.
The exclusive `before` cursor pages backwards; replies are always chronological
and include their absolute `from`. Backwards pages contain at most 2000 records.

Each snapshot or history page is capped at 512 KiB including its serialized wire
envelope. The host shrinks the contiguous range and sets `truncated` when the byte
limit reduces the requested count. A record too large for the device's line
arrives as a `RecordWithheld` placeholder carrying its size and row, and is read
on its own with `OriginalTarget::Record`; records are never split or silently
skipped.

`Subscription.after` remains the absolute next event cursor, not a count of loaded
records. A reconnect replays from that cursor exactly. Byte-limited forward tails
start at `after`; advancing the applied cursor obtains the next contiguous tail.
A fresh subscription (no cursor) starts at the latest history window. Switching
conversations retires its subscription request IDs, and stale replies cannot
replace the currently selected conversation.

## Weak networks

Reads and writes have separate lifetimes. A transport-reported disconnect fails
in-flight queries immediately with `disconnected`; the workspace refreshes its
baseline during Syncing. A read issued without a connection fails the same way.
While connected, a query waits for its result.

Retained commands use a client-generated UUID v4 key. They remain in an ordered
outbox until Ack, including across reconnects, attachment changes and client
relaunch. Native clients atomically replace an `outbox-<encoded machine id>.json`
file beside `hosts.json`, with private file permissions; browsers use the
origin's `tcode.outbox.<machine id>` localStorage entry. Clearing client data
clears these pending writes. A write goes on the wire only once it is saved, so a
write that cannot be saved is a real failure, not a successful send. Terminal
input and the terminal drawer's height are not retained: they are sent as they
happen, held in memory across a reconnect, and never saved for a relaunch.

After hello and subscription replay, every unacknowledged write is sent in queue
order without waiting for the previous Ack; the stream and the host preserve that
order, and a rejected write fails only itself. The same key is used on every
redelivery. The outbox is bounded at 256 entries and 8 MiB of serialized
entries. The oldest surplus entry fails
with `outbox_full`. A write already received by the host cannot be recalled by
client-side eviction.

The runtime retains the last 512 completed command keys and Ack results per
authenticated device, including rejected commands. Cache hits refresh their LRU
position and return the original Ack without executing again. This cache survives
a reconnect, but not a host-process restart or eviction from the 512-key
window. Exactly-once redelivery applies within that window. Keys are scoped by
the authenticated device id on the machine, never by a prefix the client
supplies, so one device's cache cannot be shared with or spoofed by another.

A host that is stopping, from the moment it begins to suspend or shut down its
threads, leaves the messages clients send to the process that starts next: a
send, a scheduled send, a steer or a confirmed relay that arrives with a key
it has not already answered gets no Ack, is not cached under that key and is
not queued. The write stays in the client's outbox and is delivered again,
under the same key, once the client reaches the new process. A message for a
thread the host holds but has not loaded makes the host load the thread and is
then taken like any other.

A command waits for its Ack for as long as the connection is up; the
transport, not the command, decides that the link is lost. Losing it fails a
command that is not retained and leaves a retained one in the outbox for
redelivery. The browser's liveness constants are in
`crates/client/src/heartbeat.rs`.

A pending user message is muted with **Sending…**, or **Waiting for connection…**
when the workspace is reconnecting or syncing. It becomes normal only after Ack.
A rejected send or outbox overflow shows an inline error with **Retry** and
**Discard**. Retrying a terminal failure creates a new action and key. One
refusal the client retries by itself: a message refused with `unknown_session`
(**This thread is no longer available on the host.**), which a host running an
older Tcode answers for a thread it holds but has not loaded, is sent again,
as a new action with a new key, when the connection next returns. Every other
refusal waits for **Retry** or **Discard**. An approval
decision in the outbox disables the approval buttons and keeps a pending caption.
Transient reconnects belong in the connection banner, not failure toasts.

### Finding the machine again

A pairing identifies the machine by its key, independently of its address.
After every successful connection the device saves the relay and the direct
addresses that actually carried it — including a direct path found later by
hole punching — so the next attempt starts from what worked last. Between
attempts the lookup service (when the
machine publishes to one) supplies the machine's current relay and addresses;
a home relay lets the two ends learn each other's direct addresses and try
hole punching, and the connection can move from **Relay** to **LAN** or **Tunnel** — or
back — without reconnecting. The path shown in the banner and the machine's
device list follows that change.

On the same network the device also looks the machine up itself, whatever the
Traverse setting, so a paired machine is found again after a new DHCP lease,
after both moved to another network, or after a restart, on a LAN with no
internet and no Traverse. There is still no list of nearby machines: the
device only ever resolves the ids it is already paired with, and only the
machine advertises. Each attempt to connect uses exactly two sources, and
nothing else:

- The addresses saved for that machine, handed over at once and dialled
  together, in the order `hosts.json` keeps them: the address that carried
  the last successful connection first, older ones after it.
- A DNS-SD browse for `_tcode._udp` (multicast DNS, UDP 5353) that runs at
  the same time for about 2.5 seconds and adds every address it finds for
  the machine as it resolves. A machine advertises one instance of that
  type while it hosts — desktop and headless alike, whatever its Traverse sources
  — with its bound UDP port and a TXT record `v=1`, `id=<machine id>`,
  `name=<machine name>`; loopback is never advertised, and the record
  follows the machine's interfaces when iroh's network monitor sees their
  addresses change. The device keeps only the
  instance whose `id` is the machine it wants. This is a standard
  advertisement, so `dns-sd -B _tcode._udp` on macOS or Android's
  `NsdManager` list it too; on iOS the app browses through the system's
  Bonjour daemon (the `NSBonjourServices` entry in `Info.plist`), and on
  Android it holds the Wi-Fi multicast lock for the browse.

A candidate address is never authorization: the QUIC handshake verifies the
machine's key, so nothing but the machine can answer. The lookup ends as soon
as the connection is up, and a change of the device's own interface addresses
starts it again at once. There is no subnet scan and no other fallback: where
the saved addresses are stale and multicast is blocked, the machine is not
found. Both the desktop app and `tcode-headless` bind UDP `47420` unless told
otherwise so that firewall rules and the invitation's port survive restarts.

With Traverse off there is no relay and no lookup service: the device has the
addresses it saved and the LAN lookup. A machine that moved to a network the
device is not on needs a new invitation.

### When nothing finds the machine

An invitation names no address ([The invitation link](pair-link.md)): a first
pairing reaches the machine through its relay, its Traverse lookup or the
DNS-SD browse above. Where none of them works — a LAN that blocks multicast
and has no internet, say — the first attempt ends without a path and the
pairing page asks for the machine's IP address instead of reporting
the transport's cause. The secret has not been sent, so the invitation is
still valid. Read the address off the machine (`Addresses:` in the
`tcode-headless serve` output, or the machine's network settings) and type
the address only, IPv4 or IPv6: the port comes from the invitation. **Try
again** (under the field on the Machines page) or **Connect** (on the paste
page) sends the same invitation again, dialling that address together with
everything the first attempt tried. If that address finds no path either,
the field says **Nothing answered at ‹address›**. The address that
carried the pairing is saved like any other, so the machine is reached there
again later. The machine's UDP port must accept
inbound traffic on the LAN for this to work.
