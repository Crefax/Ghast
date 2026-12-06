package ghast.oracle;

import java.util.List;

import static ghast.oracle.Scenario.BACK;
import static ghast.oracle.Scenario.FORWARD;
import static ghast.oracle.Scenario.JUMP;
import static ghast.oracle.Scenario.LEFT;
import static ghast.oracle.Scenario.RIGHT;
import static ghast.oracle.Scenario.SNEAK;
import static ghast.oracle.Scenario.SPRINT;

/**
 * Explosion pushes (the player knockback of the explosion packet), the same cases on every version
 * (appended to each harness's hand-written scenarios). The client adds the knockback to its velocity
 * when the packet is handled, before its next tick; on ground, in the air, in water, while flying, in the
 * same tick as a velocity packet (both orders), and seeded random pushes of every strength and direction
 * while random keys are held. Block ids come from the version: {@code stone} and {@code water} with their
 * meta (0 for the state-id versions).
 */
public final class ExplosionCases {
    private ExplosionCases() {}

    private static final int SEED = 0x5EED_E4;
    private static final int RANDOM_CASES = 12;

    private static Scenario.Explosion boom(double kx, double ky, double kz) {
        return new Scenario.Explosion(2.5, 64.0, -1.5, 4.0f, kx, ky, kz);
    }

    public static void add(List<Scenario> l, int stone, int stoneMeta, int water, int waterMeta) {
        l.add(new Scenario("explosion_ground").desc("explosion pushes while standing, then while walking")
                .fill(-16, 63, -16, 16, 63, 16, stone, stoneMeta)
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).event(0, boom(-0.4213, 0.3719, 0.6087)).run(25, 0)
                .run(5, FORWARD).event(FORWARD, boom(0.0731, 0.1, -0.0219)).run(20, FORWARD).run(5, 0));
        l.add(new Scenario("explosion_air_into_wall").desc("explosion at a sprint-jump's peak throws the player into a wall")
                .fill(-16, 63, -16, 16, 63, 16, stone, stoneMeta).fill(-4, 64, 7, 4, 68, 7, stone, stoneMeta)
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(6, FORWARD | SPRINT).run(4, FORWARD | SPRINT | JUMP)
                .event(FORWARD | SPRINT, boom(0.31, 0.92, 1.37)).run(40, FORWARD | SPRINT).run(5, 0));
        l.add(new Scenario("explosion_water").desc("explosion pushes in a water pool: still, swimming up, sneaking")
                .fill(-8, 59, -8, 8, 59, 8, stone, stoneMeta).fill(-7, 60, -7, 7, 63, 7, water, waterMeta)
                .spawn(0.5, 60, 0.5, 30, 0).run(10, 0).event(0, boom(0.5521, 0.2017, -0.3313)).run(15, 0)
                .event(JUMP, boom(-0.05, 0.75, 0.05)).run(20, JUMP).event(SNEAK, boom(0.2, -0.4, 0.2)).run(15, SNEAK));
        l.add(new Scenario("explosion_creative_flying").desc("explosion pushes a flying creative player (flight damping)")
                .fill(-16, 63, -16, 16, 63, 16, stone, stoneMeta)
                .mode(Scenario.GameMode.CREATIVE).flying(true).spawn(0.5, 70, 0.5, 0, 0).run(3, 0)
                .event(0, boom(0.8, 0.6, -0.9)).run(20, 0).event(FORWARD | JUMP, boom(-0.3, -1.1, 0.0)).run(20, FORWARD));
        l.add(new Scenario("explosion_velocity_same_tick").desc("velocity then explosion (added) and explosion then velocity (set)")
                .fill(-16, 63, -16, 16, 63, 16, stone, stoneMeta)
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0)
                .event(FORWARD, new Scenario.Velocity(2400, 3200, -800), boom(0.25, 0.125, 0.5)).run(25, FORWARD)
                .event(FORWARD, boom(1.5, 0.5, 1.5), new Scenario.Velocity(-1600, 2000, 400)).run(25, FORWARD)
                .event(0, boom(0.6, 0.0, 0.0), boom(0.0, 0.4, 0.0), boom(-0.1, 0.0, 0.7)).run(25, 0));
        l.add(new Scenario("explosion_tiny").desc("pushes below the movement thresholds (zeroed on the next tick or not)")
                .fill(-16, 63, -16, 16, 63, 16, stone, stoneMeta)
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).event(0, boom(0.002, 0.0, -0.004)).run(3, 0)
                .event(0, boom(0.0049, 0.0, 0.0051)).run(3, 0).event(0, boom(1.0e-7, 1.0e-7, -1.0e-7)).run(5, 0));
        Rng r = new Rng(SEED);
        int[] keySets = {0, FORWARD, FORWARD | SPRINT, FORWARD | SPRINT | JUMP, JUMP, BACK | LEFT, FORWARD | RIGHT | SNEAK,
                LEFT | JUMP};
        for (int i = 0; i < RANDOM_CASES; i++) {
            Scenario sc = new Scenario("explosion_random_" + i).desc("seeded random explosion pushes while random keys are held")
                    .fill(-24, 63, -24, 24, 63, 24, stone, stoneMeta)
                    .fill(-24, 64, 9, 24, 65, 9, stone, stoneMeta).fill(9, 64, -24, 9, 66, 24, stone, stoneMeta)
                    .fill(-6, 63, -6, -3, 63, -3, water, waterMeta)
                    .spawn(0.5, 64, 0.5, (float) (r.nextDouble() * 360.0 - 180.0), 0).run(3, 0);
            for (int seg = 0; seg < 8; seg++) {
                int keys = r.pick(keySets);
                if (r.chance(0.6)) {
                    // Strength 0.01 .. 4 blocks per tick, any direction.
                    double s = Math.pow(10.0, r.nextDouble() * 2.6 - 2.0);
                    double yaw = r.nextDouble() * Math.PI * 2.0;
                    double up = r.nextDouble() * 2.0 - 0.6;
                    double h = Math.sqrt(Math.max(0.0, 1.0 - Math.min(1.0, up * up)));
                    sc.event(keys, boom(s * h * Math.cos(yaw), s * Math.max(-1.0, Math.min(1.0, up)), s * h * Math.sin(yaw)));
                }
                sc.run(r.range(3, 10), keys);
            }
            l.add(sc.run(10, 0));
        }
    }
}
