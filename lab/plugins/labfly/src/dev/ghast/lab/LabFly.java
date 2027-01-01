package dev.ghast.lab;

import java.util.List;

import org.bukkit.Bukkit;
import org.bukkit.GameMode;
import org.bukkit.command.Command;
import org.bukkit.command.CommandSender;
import org.bukkit.entity.Player;
import org.bukkit.event.EventHandler;
import org.bukkit.event.Listener;
import org.bukkit.event.player.PlayerChangedWorldEvent;
import org.bukkit.event.player.PlayerGameModeChangeEvent;
import org.bukkit.event.player.PlayerJoinEvent;
import org.bukkit.event.player.PlayerResourcePackStatusEvent;
import org.bukkit.event.player.PlayerRespawnEvent;
import org.bukkit.plugin.java.JavaPlugin;
import org.bukkit.plugin.messaging.PluginMessageListener;

/**
 * Lab-only /fly: lets survival test accounts keep allowFlight, as many survival servers grant it.
 * Also logs every resource pack status a client sends, and runs a plugin channel echo
 * (lab/plugin-channels.sh): every payload on {@link #CHANNEL_IN} is logged and sent back on
 * {@link #CHANNEL_OUT}; the channels a player registered are logged a second after the join.
 * Built against the Bukkit API shared by 1.8.8 and 1.16.5 (Java 8 bytecode).
 */
public final class LabFly extends JavaPlugin implements Listener, PluginMessageListener {

    /**
     * The echo's channels: namespaced ids (1.13+) that are also legacy-safe names (at most
     * 20 characters, 1.8 - 1.12), so one name serves every lab.
     */
    static final String CHANNEL_IN = "ghast:lab_in";
    static final String CHANNEL_OUT = "ghast:lab_out";

    @Override
    public void onEnable() {
        saveDefaultConfig();
        getServer().getPluginManager().registerEvents(this, this);
        LabMenu menu = new LabMenu(this);
        getServer().getPluginManager().registerEvents(menu, this);
        getCommand("labmenu").setExecutor(menu);
        getServer().getMessenger().registerIncomingPluginChannel(this, CHANNEL_IN, this);
        getServer().getMessenger().registerOutgoingPluginChannel(this, CHANNEL_OUT);
    }

    private static String hex(byte[] b, int max) {
        StringBuilder s = new StringBuilder();
        for (int i = 0; i < b.length && i < max; i++) s.append(String.format("%02x", b[i] & 0xff));
        if (b.length > max) s.append("..");
        return s.toString();
    }

    /** Logs the payload and echoes it (Bukkit sends it only if the player registered CHANNEL_OUT). */
    @Override
    public void onPluginMessageReceived(String channel, Player p, byte[] data) {
        getLogger().info("[lab] plugin message " + p.getName() + " " + channel + " " + data.length + " "
                + hex(data, 64));
        boolean listening = p.getListeningPluginChannels().contains(CHANNEL_OUT);
        p.sendPluginMessage(this, CHANNEL_OUT, data);
        getLogger().info("[lab] plugin echo " + p.getName() + " " + CHANNEL_OUT + " " + data.length
                + (listening ? " sent" : " not sent (player does not listen)"));
    }

    /** The channels the client registered, a second after the join. */
    private void logChannelsLater(final Player p) {
        Bukkit.getScheduler().runTaskLater(this, new Runnable() {
            @Override
            public void run() {
                if (p.isOnline()) {
                    getLogger().info("[lab] listening channels " + p.getName() + " "
                            + p.getListeningPluginChannels());
                }
            }
        }, 20L);
    }

    private boolean autoFly(Player p) {
        List<String> names = getConfig().getStringList("auto-fly");
        for (String n : names) {
            if (n.equalsIgnoreCase(p.getName())) return true;
        }
        return false;
    }

    /** One tick later, so vanilla's own ability resets (respawn, gamemode) do not undo it. */
    private void grantNextTick(final Player p) {
        if (!autoFly(p)) return;
        Bukkit.getScheduler().runTask(this, new Runnable() {
            @Override
            public void run() {
                if (p.isOnline() && p.getGameMode() == GameMode.SURVIVAL) p.setAllowFlight(true);
            }
        });
    }

    @EventHandler public void onJoin(PlayerJoinEvent e) {
        grantNextTick(e.getPlayer());
        logChannelsLater(e.getPlayer());
    }
    @EventHandler public void onRespawn(PlayerRespawnEvent e) { grantNextTick(e.getPlayer()); }
    @EventHandler public void onWorld(PlayerChangedWorldEvent e) { grantNextTick(e.getPlayer()); }
    @EventHandler public void onGameMode(PlayerGameModeChangeEvent e) { grantNextTick(e.getPlayer()); }

    /** Logs the client's resource pack answers (the lab checks that they arrive). */
    @EventHandler
    public void onPackStatus(PlayerResourcePackStatusEvent e) {
        getLogger().info("[lab] resource pack status " + e.getPlayer().getName() + " " + e.getStatus());
    }

    @Override
    public boolean onCommand(CommandSender sender, Command cmd, String label, String[] args) {
        Player target;
        if (args.length >= 1) {
            target = Bukkit.getPlayerExact(args[0]);
        } else if (sender instanceof Player) {
            target = (Player) sender;
        } else {
            sender.sendMessage("Usage: /fly <player> [on|off]");
            return true;
        }
        if (target == null) {
            sender.sendMessage("Player not online");
            return true;
        }
        boolean on = args.length >= 2 ? args[1].equalsIgnoreCase("on") : !target.getAllowFlight();
        target.setAllowFlight(on);
        if (!on) target.setFlying(false);
        sender.sendMessage("Fly " + (on ? "enabled" : "disabled") + " for " + target.getName());
        return true;
    }
}
