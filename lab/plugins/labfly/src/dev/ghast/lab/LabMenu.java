package dev.ghast.lab;

import java.util.HashMap;
import java.util.Map;
import java.util.UUID;

import org.bukkit.Bukkit;
import org.bukkit.Location;
import org.bukkit.Material;
import org.bukkit.World;
import org.bukkit.command.Command;
import org.bukkit.command.CommandExecutor;
import org.bukkit.command.CommandSender;
import org.bukkit.entity.Player;
import org.bukkit.event.EventHandler;
import org.bukkit.event.Listener;
import org.bukkit.event.inventory.InventoryClickEvent;
import org.bukkit.inventory.Inventory;
import org.bukkit.inventory.InventoryHolder;
import org.bukkit.inventory.ItemStack;
import org.bukkit.plugin.java.JavaPlugin;
import org.bukkit.scheduler.BukkitTask;

/**
 * Lab-only chest menus (lab/cancelled-clicks.sh), as server plugins make them: every click in the
 * menu is cancelled; slot 1 opens the next page and slot 2 closes the menu inside the click event,
 * slot 3 opens the next page a tick later. {@code chest} is a plain chest whose clicks are left
 * alone; {@code resend} sends the player his inventory again every two ticks, until {@code quiet}.
 * {@code end} drops him into an exit portal in the End (lab/end-and-shield.sh).
 */
final class LabMenu implements Listener, CommandExecutor {

    private static final class Holder implements InventoryHolder {
        private final boolean menu;
        private Inventory inventory;

        Holder(boolean menu) {
            this.menu = menu;
        }

        @Override
        public Inventory getInventory() {
            return inventory;
        }
    }

    private final JavaPlugin plugin;
    private final Map<UUID, BukkitTask> resend = new HashMap<>();

    LabMenu(JavaPlugin plugin) {
        this.plugin = plugin;
    }

    private static Inventory make(boolean menu) {
        Holder h = new Holder(menu);
        h.inventory = Bukkit.createInventory(h, 27, menu ? "Lab menu" : "Lab chest");
        h.inventory.setItem(0, new ItemStack(Material.STONE, 5));
        h.inventory.setItem(1, new ItemStack(Material.APPLE));
        h.inventory.setItem(2, new ItemStack(Material.BREAD));
        h.inventory.setItem(3, new ItemStack(Material.ARROW));
        return h.inventory;
    }

    @EventHandler
    public void onClick(InventoryClickEvent e) {
        InventoryHolder h = e.getInventory().getHolder();
        if (!(h instanceof Holder) || !((Holder) h).menu) return;
        e.setCancelled(true);
        final Player p = (Player) e.getWhoClicked();
        if (e.getRawSlot() == 1) p.openInventory(make(true));
        if (e.getRawSlot() == 2) p.closeInventory();
        if (e.getRawSlot() == 3) {
            Bukkit.getScheduler().runTask(plugin, new Runnable() {
                @Override
                public void run() {
                    p.openInventory(make(true));
                }
            });
        }
    }

    /** Drops the player into an exit portal block in the End. */
    private static boolean toEndPortal(Player p) {
        World end = null;
        for (World w : Bukkit.getWorlds()) {
            if (w.getEnvironment() == World.Environment.THE_END) end = w;
        }
        Material portal = Material.matchMaterial("END_PORTAL");
        if (portal == null) portal = Material.matchMaterial("ENDER_PORTAL");
        if (end == null || portal == null) return false;
        Location at = new Location(end, 100.5, 91.0, 0.5);
        at.getChunk().load();
        end.getBlockAt(100, 89, 0).setType(Material.OBSIDIAN);
        end.getBlockAt(100, 90, 0).setType(portal);
        return p.teleport(at.add(0.0, 3.0, 0.0));
    }

    @Override
    public boolean onCommand(CommandSender sender, Command cmd, String label, String[] args) {
        if (!(sender instanceof Player) || args.length != 1) return false;
        final Player p = (Player) sender;
        switch (args[0]) {
            case "menu":
            case "chest":
                p.openInventory(make(args[0].equals("menu")));
                return true;
            case "resend":
            case "quiet":
                BukkitTask old = resend.remove(p.getUniqueId());
                if (old != null) old.cancel();
                if (args[0].equals("quiet")) return true;
                resend.put(p.getUniqueId(), Bukkit.getScheduler().runTaskTimer(plugin, new Runnable() {
                    @Override
                    public void run() {
                        if (p.isOnline()) p.updateInventory();
                    }
                }, 2L, 2L));
                return true;
            case "end":
                return toEndPortal(p);
            default:
                return false;
        }
    }
}
