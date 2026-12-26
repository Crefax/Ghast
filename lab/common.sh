# Sourced by the lab scripts. Everything the servers need lives under lab/servers/ (git-ignored).
LAB_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SERVERS="$LAB_ROOT/servers"
DL="$SERVERS/dl"
JDKS="${JDKS:-$HOME/.local/jdks}"   # Temurin JDKs/JREs; a missing one is downloaded here
LAB_HEAP="${LAB_HEAP:-896M}"
# The example binaries the scripts run (LAB_EXAMPLES: another build, e.g. one of a clean worktree).
EXAMPLES="${LAB_EXAMPLES:-$LAB_ROOT/../target/release/examples}"
# Test accounts (offline mode): opped on both servers; the first one gets auto-fly.
LAB_OPS="${LAB_OPS:-GhastBot GhastBot2 GhastBot3 GhastBot4 GhastBot5 GhastBot6 GhastBot7 GhastBot8 GhastBot9 GhastBot10 GhastBot11 GhastBot13 Baseline Baseline2}"
LAB_BOT="${LAB_BOT:-GhastBot}"
# Accounts the lab /fly plugin gives allowFlight on join (read at server start).
LAB_FLY="${LAB_FLY:-GhastBot GhastBot5}"

GRIM_JAR=grimac-bukkit-2.3.73.jar
GRIM_URL=https://cdn.modrinth.com/data/LJNGWSvH/versions/1FIGlM6Q/grimac-bukkit-2.3.73.jar
GRIM_SHA=a095331a8ba47286b27bdb9b51f0d35ae4a227632a2c50b25cedba85439f1810

# lab_select <1.8|1.12|1.16|26.1|26.2|26.3|26.4|1.12.1|1.16.2|1.16.3|1.16.4|26.4.1>: sets VER, GAME (the
# client's version name), FAMILY, DIR, PORT, SERVER_KIND (paper|vanilla), PAPER_JAR, PAPER_URL, PAPER_SHA, JAVA, GRIM_*
lab_select() {
  VANILLA_SERVER_SHA1=""; PATCHED_JAR=""; SERVER_KIND=paper
  case "${1:-}" in
    1.8|1.8.8|1.8.9|18)
      VER=1.8; PORT=25618; JAVA_MAJOR=21; JAVA_FLAGS="-DIReallyKnowWhatIAmDoingISwear=true"
      PAPER_JAR=paper-1.8.8-445.jar
      PAPER_SHA=7ff6d2cec671ef0d95b3723b5c92890118fb882d73b7f8fa0a2cd31d97c55f86 ;;
    1.12|1.12.2|112)
      # Grim 2.3.73 needs Java 17; Paper 1.12.2 (last build 1620) runs on it when told to ignore it
      VER=1.12; PORT=25612; JAVA_MAJOR=17; JAVA_FLAGS="-DPaper.IgnoreJavaVersion=true"
      PAPER_JAR=paper-1.12.2-1620.jar
      PAPER_SHA=3a2041807f492dcdc34ebb324a287414946e3e05ec3df6fd03f5b5f7d9afc210 ;;
    1.12.1)
      # Protocol 338 (VarInt keep-alive): the GameVersion::V1_12_1 row, served by the 1.12.2 code.
      VER=1.12.1; PORT=25611; JAVA_MAJOR=17; JAVA_FLAGS="-DPaper.IgnoreJavaVersion=true"
      PAPER_JAR=paper-1.12.1-1204.jar
      PAPER_SHA=dba2219d674ad85e4ef2c41931d34b6fa4be75a887973ecaaf286727a03812da
      VANILLA_SERVER_SHA1=561c7b2d54bae80cc06b05d950633a9ac95da816
      # Its Paperclip refuses Java 9+ (SystemClassLoader not URLClassLoader): the patched server
      # jar it writes is started directly.
      PATCHED_JAR=cache/patched_1.12.1.jar ;;
    1.16.2)
      # Protocol 751 (GameVersion::V1_16_2), served by the 1.16.5 code; Java 17 like the 1.16 lab.
      VER=1.16.2; PORT=25642; JAVA_MAJOR=17; JAVA_FLAGS="-DPaper.IgnoreJavaVersion=true"
      PAPER_JAR=paper-1.16.2-189.jar
      PAPER_SHA=e5e10517daaa9bd6d54a8a0d22d866e31da7c1b47cb9e425ffaac236fde75ec9 ;;
    1.16.3)
      # Protocol 753 (GameVersion::V1_16_3), served by the 1.16.5 code.
      VER=1.16.3; PORT=25643; JAVA_MAJOR=17; JAVA_FLAGS="-DPaper.IgnoreJavaVersion=true"
      PAPER_JAR=paper-1.16.3-253.jar
      PAPER_SHA=940303ee5f5bcc08377e388ea1c1daa109c1ac8c4d189dc67de1106853f2fc23 ;;
    1.16.4)
      # Protocol 754 like 1.16.5 (the client's V1_16_5 row): a 1.16.4 server build.
      VER=1.16.4; PORT=25644; JAVA_MAJOR=17; JAVA_FLAGS="-DPaper.IgnoreJavaVersion=true"
      PAPER_JAR=paper-1.16.4-416.jar
      PAPER_SHA=963268ed564ac7d2ec076463e921ffa09570235f587bbd1a4d91a23ca4264b66 ;;
    1.16|1.16.5|116)
      # Grim 2.3.73 needs Java 17; Paper 1.16.5 runs on it but refuses it without -DPaper.IgnoreJavaVersion
      VER=1.16; PORT=25616; JAVA_MAJOR=17; JAVA_FLAGS="-DPaper.IgnoreJavaVersion=true"
      PAPER_JAR=paper-1.16.5-794.jar
      PAPER_SHA=e67da4851d08cde378ab2b89be58849238c303351ed2482181a99c2c2b489276 ;;
    26.1|26.1.1|26.1.2|261)
      # Protocol 775 (26.1 - 26.1.2): Paper 26.1.2 (final build 74) needs Java 25; Grim 2.3.74 is the
      # first release with native 26.x support (no ViaVersion).
      VER=26.1; PORT=25626; JAVA_MAJOR=25; JAVA_FLAGS=""
      PAPER_JAR=paper-26.1.2-74.jar
      PAPER_SHA=1d70b1dab9cf4a6de615209a536f3a45a2186240253c428213ce2188ab95e5f7
      GRIM_JAR=grimac-bukkit-2.3.74.jar
      GRIM_URL=https://cdn.modrinth.com/data/LJNGWSvH/versions/baDrVvfo/grimac-bukkit-2.3.74.jar
      GRIM_SHA=3ac71c0b6ef8ab586c1dd3ab4c0b3254394ef39d048e4985efb2898b9fef628c ;;
    26.2|262)
      # Protocol 776 (26.2): Paper 26.2 build 135 (stable), Java 25; Grim 2.3.74 lists 26.2.
      VER=26.2; PORT=25634; JAVA_MAJOR=25; JAVA_FLAGS=""
      PAPER_JAR=paper-26.2-135.jar
      PAPER_SHA=ef3dbc68b013deafdbbee3bebf1ba351671ebcda94a8f136809b7532d5ba2fe1
      GRIM_JAR=grimac-bukkit-2.3.74.jar
      GRIM_URL=https://cdn.modrinth.com/data/LJNGWSvH/versions/baDrVvfo/grimac-bukkit-2.3.74.jar
      GRIM_SHA=3ac71c0b6ef8ab586c1dd3ab4c0b3254394ef39d048e4985efb2898b9fef628c ;;
    26.3|263)
      # Protocol 777 (26.3): Paper 26.3 build 263 (stable), Java 25; Grim 2.3.74 lists 26.3.
      VER=26.3; PORT=25636; JAVA_MAJOR=25; JAVA_FLAGS=""
      PAPER_JAR=paper-26.3-263.jar
      PAPER_SHA=949a1b05063d5bfd9ca324509d1d4726f2051e5bc81bc5f6f5d96f56f3a6e392
      GRIM_JAR=grimac-bukkit-2.3.74.jar
      GRIM_URL=https://cdn.modrinth.com/data/LJNGWSvH/versions/baDrVvfo/grimac-bukkit-2.3.74.jar
      GRIM_SHA=3ac71c0b6ef8ab586c1dd3ab4c0b3254394ef39d048e4985efb2898b9fef628c ;;
    26.4|264)
      # Protocol 778 (26.4): the VANILLA server from Mojang (Java 25), no anticheat and no lab
      # plugin: the labs run no unstable builds, and Grim for 26.4.x is alpha, Paper 26.4 alpha
      # (both exist since December 2026). No /fly: the auto-fly
      # accounts cannot fly here. Every "0 Grim flags" result on this lab is vacuous; the
      # server's own "moved wrongly / too quickly" lines are the movement check.
      VER=26.4; PORT=25638; JAVA_MAJOR=25; JAVA_FLAGS=""; SERVER_KIND=vanilla
      PAPER_JAR=minecraft_server-26.4.jar
      PAPER_SHA=1b7108022d738aa558ae4834cc361f9fc0082f63b9d4962f21b191866e62465d
      PAPER_URL=https://piston-data.mojang.com/v1/objects/61082a6d523bb729ae1e775a0c3c74bdee576c27/server.jar
      GRIM_JAR=""; GRIM_URL=""; GRIM_SHA="" ;;
    26.4.1|2641)
      # Protocol 779 (GameVersion::V26_4_1), served by the 26.4 code: Mojang's VANILLA server like
      # the 26.4 lab, for the same reason (no unstable builds: Grim for 26.4.x is alpha, Paper
      # 26.4.1 beta).
      VER=26.4.1; PORT=25641; JAVA_MAJOR=25; JAVA_FLAGS=""; SERVER_KIND=vanilla
      PAPER_JAR=minecraft_server-26.4.1.jar
      PAPER_SHA=ca9ff6a1b27e603d4abb3660eb00884019675471f8cfe99a4f4659d2c79ffa96
      PAPER_URL=https://piston-data.mojang.com/v1/objects/20079a472e74225dc17f924ae69eb7710b372f58/server.jar
      GRIM_JAR=""; GRIM_URL=""; GRIM_SHA="" ;;
    *) echo "usage: $(basename "$0") <1.8|1.12|1.16|26.1|26.2|26.3|26.4|1.12.1|1.16.2|1.16.3|1.16.4|26.4.1> ..." >&2; exit 2 ;;
  esac
  # PAPER_JAR / PAPER_URL / PAPER_SHA name the server jar, also for a vanilla lab (SERVER_KIND=vanilla).
  [ "$SERVER_KIND" = vanilla ] || PAPER_URL="https://fill-data.papermc.io/v1/objects/$PAPER_SHA/$PAPER_JAR"
  DIR="$SERVERS/$VER"
  # LAB_PORT: another port for this run (when something else holds the lab's own port); start.sh
  # writes it into server.properties, the other scripts connect to it.
  PORT=${LAB_PORT:-$PORT}
  case "$VER" in 1.8) GAME=1.8.9 ;; 1.12) GAME=1.12.2 ;; 1.16) GAME=1.16.5 ;; *) GAME=$VER ;; esac
  # The lab family whose server template and field commands this server takes.
  case "$VER" in 1.12.*) FAMILY=1.12 ;; 1.16.*) FAMILY=1.16 ;; 26.4.*) FAMILY=26.4 ;; *) FAMILY=$VER ;; esac
}

# when_joined <bot> <console command>...: waits (30 s at most) until the server's log says that the bot
# logged in after this call, then runs the commands. A give or tp to a player who is not online yet does
# nothing, and how long a join takes depends on the load of the machine. (Every server logs this line;
# "joined the game" is missing from the Paper logs of 1.8 and 1.12.)
when_joined() {
  local bot=$1 log="$DIR/logs/latest.log" from i; shift
  from=$(wc -l < "$log")
  for ((i = 0; i < 150; i++)); do
    # not `tail | grep -q`: with pipefail the SIGPIPE of tail on a long log would hide the match
    if grep -aq "$bot\[.*logged in with entity id" < <(tail -n +"$((from + 1))" "$log"); then
      "$LAB_ROOT/console.sh" "$VER" "$@" >/dev/null; return
    fi
    sleep 0.2
  done
  echo "$bot did not log in within 30 s: not run: $*" >&2; return 1
}

is_modern() { # the selected lab runs a 26.x server
  case "$VER" in 26.*) return 0 ;; *) return 1 ;; esac
}

is_vanilla() { # the selected lab runs Mojang's server: no Grim, no lab plugin
  [ "$SERVER_KIND" = vanilla ]
}

java_home() { # java_home <major>: prints a Temurin home for that major, downloading it on first use
  local m=$1 d
  d=$(ls -d "$JDKS"/jdk-"$m".* "$JDKS"/jdk-"$m"+* "$HOME/.local/jdk$m" 2>/dev/null | sort -V | tail -1)
  if [ -z "$d" ] || [ ! -x "$d/bin/java" ]; then
    mkdir -p "$JDKS/dl"; local t="$JDKS/dl/temurin-$m.tar.gz"
    curl -fsSL -o "$t" "https://api.adoptium.net/v3/binary/latest/$m/ga/linux/x64/jdk/hotspot/normal/eclipse" >&2
    d="$JDKS/$(tar -tzf "$t" | head -1 | cut -d/ -f1)"; tar -xzf "$t" -C "$JDKS"; rm -f "$t"
  fi
  echo "$d"
}

lab_pid() { # prints the server's pid if it is running
  local p; p=$(cat "$DIR/server.pid" 2>/dev/null) || return 1
  [ -n "$p" ] && kill -0 "$p" 2>/dev/null && grep -qa "${PATCHED_JAR:-$PAPER_JAR}" "/proc/$p/cmdline" 2>/dev/null && echo "$p"
}

fetch() { # fetch <url> <dest> <sha256>
  [ -f "$2" ] && echo "$3  $2" | sha256sum -c --quiet 2>/dev/null && return 0
  mkdir -p "$(dirname "$2")"
  curl -fsSL -o "$2.part" "$1"
  echo "$3  $2.part" | sha256sum -c --quiet
  mv "$2.part" "$2"
}

offline_uuid() { # Java UUID.nameUUIDFromBytes("OfflinePlayer:<name>")
  python3 -c 'import hashlib,sys,uuid; b=bytearray(hashlib.md5(("OfflinePlayer:"+sys.argv[1]).encode()).digest()); b[6]=b[6]&0x0f|0x30; b[8]=b[8]&0x3f|0x80; print(uuid.UUID(bytes=bytes(b)))' "$1"
}
