# Notes taken why onboarding a new piece of types of ants hardware

> April 14, 2024

## Hardware onboarding

Unbox the board, in my case I had a Libre AML-S905X-CC.

Following
<https://medium.com/@johnhebron/setting-up-a-le-potato-raspberry-pi-alternative-with-ubuntu-server-22-04-linux-from-scratch-8b7c22c8e4b1>
download the version, I did
`ubuntu-22.04.3-preinstalled-server-arm64+aml-s905x-cc.img.xz` unzipped it with:

```bash
unxz ubuntu-22.04.3-preinstalled-server-arm64+aml-s905x-cc.img.xz
```

Using Balena Etcher (`brew install balenaetcher`) plug in the microSD card and
flash it.

Plug in Ethernet _before_ power, to initialize on the network. Find it with:

```bash
nmap -sL 192.168.1.0/24 | grep ubuntu
```

Note that the `.2` is specific to houze, some networks have a different 3rd
octet. Or something like

```bash
$ arp -a | grep ubuntu
ubuntu-22 (192.168.2.95) at 82:de:6c:c4:68:a9 on en0 ifscope [ethernet]
```

## Local network

### Change the hostname

Go to <http://mynetworksettings.com> and select the device. Change the hostname
of the new device to `antworker<num>` in the web terminal, if not already done
so.

### Reserve the local dynamic IP

To keep this local IP reserved on the network so it doesn't change anymore, go
to <http://192.168.1.1> > My Devices > Ethernet, and select the current
antworker.

Make sure to select the IP it is on as _Reserved_.

### Open a debugging SSH port

Open a debugging port used for reading logs if not on the current network.

```txt
Name:           ssh-antworker<num>
Protocol:       Both
Internal Port:  22
External Port:  13<num>
Device:         antworker<num>
```

For example:

```txt
Name:           ssh-antworker002
Protocol:       Both
Internal Port:  22
External Port:  13002
Device:         antworker002
```

## User setup

SSH in with `ubuntu@<ip>`. Mine was `192.168.2.53`. Then change the password to
any temporary ubuntu password (`typesofants`).

Create an `ant` user on the host, and rename the `ubuntu` group to the `ants`
group:

```bash
sudo adduser ant
sudo usermod -aG ubuntu ant
sudo groupmod -n ants ubuntu

echo "Adding to USB-using group..."
sudo usermod -aG lp ant
```

Add the `ant` user to be able to `sudo` by adding via `visudo`:

```txt
root  ALL=(ALL:ALL) ALL
ant   ALL=(ALL:ALL) ALL
```

Then exit, and log back in with `ant@<ip>`.

## Host networking

In `/etc/cloud/cloud.cfg` change `preserve_hostname: false` to `true`.

Change the hostname to the one you decide on for this machine. Others are named
`antworker<num>`. Set it with:

```bash
export ANT_HOSTNAME=antworker<num>
sudo hostnamectl set-hostname $ANT_HOSTNAME
sudo cat /etc/hostname
```

and make sure it's the right output. Also add a line to `cat /etc/hosts`:

```txt
127.0.1.1  $ANT_HOSTNAME
```

and that's it!

## Networking

To get DNS working, go to the
[CloudFlare Domain](https://dash.cloudflare.com/3196bd788e22028260c62531239ac7c2/typesofants.org/dns/records)
and add a record for `antworker<num>.hosts.typesofants.org` pointing to the
LOCAL IP. This makes local lookups work, but doesn't expose anything.

To get the SSH key you have working to login to that user, locally from your Mac
on the network, run:

```bash
ssh-copy-id -i ~/.ssh/id_typesofants_ed25519 ant@<hostname>.hosts.typesofants.org
```

Please! Test logging into this machine with `ssh2ant <hostname_or_num>` and make
sure it works before logging out again! Finally, restart the various services we
have changed with, on the new host:

```bash
sudo systemctl restart sshd
```

and remove the default user, either `ubuntu` or `pi`:

```bash
sudo deluser ubuntu
sudo deluser pi
```

Then logout, you can log back in with:

```bash
ssh2ant <number>
```

## Tool onboarding

Then, run (this will take a while):

```bash
sudo apt update
sudo apt upgrade
sudo apt install -y net-tools dirmngr ca-certificates software-properties-common apt-transport-https lsb-release curl
sudo apt-get install -y autoconf
sudo snap install jq docker btop
echo 'PATH="/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin:/usr/games:/usr/local/games:/snap/bin"' | sudo tee /etc/environment
```

Install NodeJS with NVM like:

```bash
wget -qO- https://raw.githubusercontent.com/nvm-sh/nvm/v0.40.3/install.sh | bash
source ~/.bashrc
nvm install --lts
ln -s $(nvm which node) /home/ant/.nvm/versions/node/current
node -v
```

Install a postgresql client matching the version `ant-data-farm` uses:

```bash
sudo sh -c 'echo "deb http://apt.postgresql.org/pub/repos/apt $(lsb_release -cs)-pgdg main" > /etc/apt/sources.list.d/pgdg.list'
wget -qO- https://www.postgresql.org/media/keys/ACCC4CF8.asc | sudo tee /etc/apt/trusted.gpg.d/pgdg.asc &>/dev/null
sudo apt update
sudo apt install -y postgresql-client-15 postgresql-client-17
```

## Terminal setup

To get cmd+left, opt+left, and other keybinds to work remotely, from the local
computer run:

```bash
infocmp -x xterm-ghostty | ssh -i ~/.ssh/id_typesofants_ed25519 ant@$ANTWORKER.hosts.typesofants.org -- tic -x -
```

And set it to be globally available (on the host):

```bash
sudo ln -s $HOME/.terminfo/x/xterm-ghostty /usr/share/terminfo/x/xterm-ghostty
```

And enable colors for the terminal by editing the `~/.bashrc` file:

```diff
case "$TERM" in
-    xterm-color|*-256color) color_prompt=yes;;
+    xterm-color|*-256color|xterm-ghostty) color_prompt=yes;;
esac
```

## Docker installation

Make sure you can use `docker` tools:

```bash
sudo groupadd docker
sudo usermod -aG docker ant
newgrp docker
sudo systemctl restart snap.docker.dockerd.service
```

Alternatively, if the `systemctl restart` command doesn't work, this might:

```bash
sudo systemctl restart docker
```

Make sure Docker is up by getting a response from `docker ps`. You might need to
`sudo reboot`, which is safe at this point.

## Other tools installation

Install `mo`, a mustache template implementation.

```bash
mkdir -p ~/installs

curl -sSL https://raw.githubusercontent.com/tests-always-included/mo/master/mo \
  -o ~/installs/mo
chmod +x ~/installs/mo

echo 'export PATH="$PATH:/home/ant/installs"' >> ~/.bashrc
source ~/.bashrc
```

## CPU frequency

A host running a database or the gateway keeps its CPUs at their top frequency,
see `images/typesofants-cpu-performance.service`. From the repository's root,
for a host like antworker006:

```bash
ah system apply-boot-unit typesofants-cpu-performance 006
ssh antworker006.hosts.typesofants.org \
  'cat /sys/devices/system/cpu/cpu*/cpufreq/scaling_governor'
```

Every CPU then says `performance`, after a reboot too. To hand them back to
schedutil:

```bash
ssh -t antworker006.hosts.typesofants.org \
  'sudo systemctl disable --now typesofants-cpu-performance.service'
```

## zswap's pool

Every host keeps zswap's compressed pages in zsmalloc, not z3fold, whose leaked
handles fill the kernel's unreclaimable slab, see
`images/typesofants-zswap-zsmalloc.service`. From the repository's root, for
every host, or for a new one like antworker010:

```bash
ah system apply-boot-unit typesofants-zswap-zsmalloc
ah system apply-boot-unit typesofants-zswap-zsmalloc 010
ssh antworker010.hosts.typesofants.org 'cat /sys/module/zswap/parameters/zpool'
```

It then says `zsmalloc`, after a reboot too. The handles z3fold already left
behind are only freed by a reboot.

`ah system apply-boot-unit` applies any of `images/typesofants-*.service`: it
installs the file as `images/` has it now, enables it for every boot, and starts
it, or starts it again when it was already there. Without hosts it applies to
every host `ant-host-agent` deploys to, and it asks once for the `ant` user's
sudo password.

## Pressure stall information

The hosts' kernel builds pressure stall information, how long tasks waited on
CPU, memory and IO, but leaves it off (`CONFIG_PSI_DEFAULT_DISABLED=y`) until
the kernel's command line says `psi=1`. Without it there is no `/proc/pressure`,
and node_exporter's `pressure` collector fails, so
`node_scrape_collector_success{collector="pressure"}` is 0. It can't be turned
on while the host runs, so it isn't a boot unit:
`images/grub.d/90-typesofants-psi.cfg` adds it to grub's command line. From the
repository's root, for every host, or for a new one like antworker010:

```bash
ah system apply-grub-file 90-typesofants-psi
ah system apply-grub-file 90-typesofants-psi 010
```

Each host's line ends with the command line it will boot with, `psi=1` in it.
Nothing running changes; the host takes it at its next boot, whenever that is.
After a reboot, one host at a time, waiting for its services to come back:

```bash
ssh antworker010.hosts.typesofants.org 'cat /proc/pressure/cpu'
```

has its `some` and `full` lines, and the host's
`node_scrape_collector_success{collector="pressure"}` is 1. A host installed
from the amd64 image gets the same line from `images/cloud-init/user-data`.

`ah system apply-grub-file` applies any of `images/grub.d/*.cfg`: it installs
the file in `/etc/default/grub.d/` as `images/grub.d/` has it now and runs
`update-grub`. When `update-grub` refuses the file, the host is left as it was,
since a broken file would fail every `update-grub` after it, a kernel upgrade's
too. Without hosts it applies to every host `ant-host-agent` deploys to, and it
asks once for the `ant` user's sudo password.

## PipeWire

Ubuntu's image turns on PipeWire, a desktop's audio, for every user, so each SSH
login starts it in the `ant` user's session, where it logs an error for the
missing `pactl`. ant-lumberjack counts that toward `host.log.errors`, which then
fires on a day of logins. Mask it for every user, once: the mask is kept in
`/etc/systemd/user/`, across reboots and upgrades.

```bash
ssh -t antworker<num>.hosts.typesofants.org \
  'sudo systemctl --global mask pipewire.socket pipewire.service pipewire-pulse.socket pipewire-pulse.service wireplumber.service'
```

The next login starts none of them, and `ah tool logs user@1001:host --host
antworker<num> --level error` stays empty.

## Record in `services.jsonc`

Record the host in `services.jsonc` to receive deployments. Mark at least
`ant-host-agent` being deployed `prod`-ly there.

## Install the bootstrap services

ant-host-agent serves only mutual TLS, as `machine.<host>`, so it answers
nothing until the host has its certificate, and the host gets it from
ant-notary-agent, which finds ant-notary through Consul. So the three come first,
by hand, before anything can be deployed: ant-matchmaker (Consul),
ant-notary-agent (spire-agent) and ant-host-agent. Each is whatever build is
current that day; the first deploy of each replaces it, and from then on they're
deployed like every project. Their identity survives that: spire-agent keeps its
key and certificate in its `PERSIST_DIR`.

From the repository's root:

```bash
export ANTWORKER=antworker010
export HOST=$ANTWORKER.hosts.typesofants.org
for project in ant-matchmaker ant-notary-agent ant-host-agent; do
  ah build $project   # prints the artifact's path for each architecture
done
```

For each project, with `ARTIFACT` the path printed for the host's architecture:

```bash
export PROJECT=ant-matchmaker ARTIFACT=<path>
scp $ARTIFACT $HOST:/tmp/$PROJECT.tar.gz
ssh $HOST "mkdir -p ~/service/$PROJECT/bootstrap ~/persist/$PROJECT \
  && tar -C ~/service/$PROJECT/bootstrap -xzf /tmp/$PROJECT.tar.gz \
  && ln -sfn ~/service/$PROJECT/bootstrap ~/service/$PROJECT/current"
```

Their secrets, where ant-host-agent writes a deployed project's, readable only by
root:

```bash
ah tool secret read prod consul_gossip_encryption_key \
  | ssh $HOST 'sudo install -D -m 0400 /dev/stdin /etc/credstore/typesofants/ant-matchmaker/consul_gossip_encryption_key.secret'
ah tool secret read prod notary_roots \
  | ssh $HOST 'sudo install -D -m 0400 /dev/stdin /etc/credstore/typesofants/ant-notary-agent/notary_roots.secret'
```

A unit for each, on the host, as root, like the ones ant-host-agent writes but
simpler, which the first deploy of each rewrites:

```bash
for project in ant-matchmaker ant-notary-agent ant-host-agent; do
  credentials=$(for f in /etc/credstore/typesofants/$project/*.secret; do
    [ -e "$f" ] && echo "LoadCredential=$(basename $f):$f"; done)
  sudo tee /etc/systemd/system/$project.service >/dev/null <<UNIT
[Unit]
Description=$project

[Service]
Type=simple
EnvironmentFile=/home/ant/service/$project/current/.env
$credentials
Environment=TYPESOFANTS_SECRET_DIR=/run/credentials/%n
ExecStart=/home/ant/service/$project/current/run.sh
WorkingDirectory=/home/ant/service/$project/current
Slice=typesofants.slice
Restart=always

[Install]
WantedBy=multi-user.target
UNIT
done
sudo systemctl daemon-reload
sudo systemctl enable --now ant-matchmaker ant-notary-agent ant-host-agent
```

The units give ant-matchmaker no certificate, `TYPESOFANTS_TLS_DIR`, so it
serves its API on 127.0.0.1 alone until its first deploy gives it one
(`projects/ant-matchmaker/.anthill/run.sh`). It joins the cluster all the same:
gossip and the servers' RPC take no certificate.

Then, from the laptop, the host's join token and `machine.<host>` entry
(`docs/operating-ant-notary.md`, a new host):

```bash
ah tool notary join $ANTWORKER
ssh $HOST 'sudo systemctl restart ant-notary-agent'   # within the token's 10 minutes
```

ant-notary-agent joins with the token at its next start, the restart.
ant-host-agent has written its own identity unit,
`ant-host-agent-identity.service`, and starts serving once ant-identity
publishes its certificate; until then it logs ANT-ERR-220 each minute. Check it answers:

```bash
ah curl ant-host-agent:infra/ping --host $ANTWORKER
```

Then deploy as usual: the first deploy of each bootstrap service puts it under
ant-host-agent like every other project.
