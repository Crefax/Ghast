import java.io.PrintStream;
import java.lang.reflect.Constructor;
import java.lang.reflect.Field;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;
import java.lang.reflect.Modifier;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.Random;
import java.util.TreeMap;
import java.util.function.Function;
import net.minecraft.client.model.Model;
import net.minecraft.client.model.geom.LayerDefinitions;
import net.minecraft.client.model.geom.ModelPart;
import net.minecraft.client.model.geom.builders.LayerDefinition;
import net.minecraft.client.renderer.entity.state.EntityRenderState;
import net.minecraft.world.InteractionHand;
import net.minecraft.world.entity.AnimationState;
import net.minecraft.world.item.component.SwingAnimation;

/**
 * Poses the models of a real 26.x client in random states and writes where every part went: what web/test/entity/oracle.test.ts
 * compares the page's own poses with. The output has the client's geometry in it, so it is not kept in the repository.
 *
 * Run with the client jar and its libraries on the class path:
 * `java -cp <client.jar>:<libraries> PoseTables.java <list> <file to write to> [states per model]`; a line of the list is
 * `<class in snake case without Model> <model>#<layer>`, for example `cow cow#main`.
 */
public class PoseTables {
   static final Random RANDOM = new Random(42);

   static String snake(String s) {
      return s.replaceAll("(?<!^)([A-Z])", "_$1").toLowerCase(java.util.Locale.ROOT);
   }

   static Class<?> find(Map<String, Class<?>> classes, String pose) {
      return classes.get(pose);
   }

   /** The state every class of the model can read: the most derived type any `setup…` or `animate…` method takes. */
   static Class<?> stateOf(Class<?> model) {
      Class<?> best = EntityRenderState.class;
      for (Class<?> c = model; c != null && c != Object.class; c = c.getSuperclass()) {
         for (Method m : c.getDeclaredMethods()) {
            for (Class<?> p : m.getParameterTypes()) {
               if (best.isAssignableFrom(p)) {
                  best = p;
               }
            }
         }
      }
      return best;
   }

   static ModelPart root;

   static Model<?> make(Class<?> type, ModelPart part) throws Exception {
      for (Constructor<?> c : type.getDeclaredConstructors()) {
         c.setAccessible(true);
         Class<?>[] p = c.getParameterTypes();
         if (p.length == 1 && p[0] == ModelPart.class) {
            return (Model<?>)c.newInstance(part);
         }
         if (p.length == 2 && p[0] == ModelPart.class && p[1] == boolean.class) {
            return (Model<?>)c.newInstance(part, false);
         }
         if (p.length == 2 && p[0] == ModelPart.class && p[1] == Function.class) {
            return (Model<?>)c.newInstance(part, (Function<Object, Object>)o -> null);
         }
      }
      throw new IllegalStateException("no constructor");
   }

   static float between(double a, double b) {
      return (float)(a + RANDOM.nextDouble() * (b - a));
   }

   /** A value the client could have in a field of this name. */
   static float value(String n, float age) {
      return switch (n) {
         case "ageInTicks" -> age;
         case "walkAnimationPos" -> between(0, 60);
         case "walkAnimationSpeed" -> RANDOM.nextInt(4) == 0 ? 0 : between(0, 1);
         case "yRot" -> between(-75, 75);
         case "xRot" -> between(-60, 60);
         case "ageScale", "scale", "speedValue" -> RANDOM.nextBoolean() ? 1 : between(0.5, 2);
         case "swingAnimation" -> RANDOM.nextBoolean() ? 0 : between(0.01, 0.99);
         case "maxCrossbowChargeDuration", "maxCrossbowChageDuration" -> 25;
         case "ticksUsingItem" -> between(0, 40);
         case "bodyRot", "yBodyRot", "yHeadRot" -> between(-180, 180);
         case "elytraRotX", "elytraRotY", "elytraRotZ" -> between(-1.5, 1.5);
         case "capeFlap" -> between(-6, 32);
         case "capeLean" -> between(0, 150);
         case "capeLean2" -> between(-20, 20);
         case "attackTicksRemaining", "attackAnimationRemainingTicks" -> RANDOM.nextBoolean() ? 0 : between(0, 10);
         case "stunnedTicksRemaining" -> RANDOM.nextBoolean() ? 0 : between(0, 40);
         case "flap", "flapTime", "tailAnimation", "rowingTimeLeft", "rowingTimeRight" -> between(0, 30);
         case "tailAngle", "headRollAngle", "headEatAngleScale", "tentacleAngle", "rammingXHeadRot" -> between(-1, 1);
         case "shakeAnim" -> between(0, 2);
         case "crouchAmount" -> between(0, 5);
         case "jumpCooldown" -> RANDOM.nextBoolean() ? 0 : between(0, 55);
         case "shake" -> between(-3, 7);
         default -> RANDOM.nextInt(3) == 0 ? 0 : between(0, 1);
      };
   }

   /** Fills the fields of a state and writes them. */
   static void fill(Object state, StringBuilder out) throws Exception {
      float age = between(20, 500);
      String sep = "";
      for (Class<?> c = state.getClass(); c != null && c != Object.class; c = c.getSuperclass()) {
         for (Field f : c.getDeclaredFields()) {
            if (Modifier.isStatic(f.getModifiers())) {
               continue;
            }
            f.setAccessible(true);
            Class<?> t = f.getType();
            String n = f.getName(), v = null;
            if (t == float.class) {
               float x = value(n, age);
               f.setFloat(state, x);
               v = Float.toString(x);
            } else if (t == int.class && !n.equals("lightCoords") && !n.equals("outlineColor")) {
               int x = n.equals("id") || n.equals("entityId") ? RANDOM.nextInt(1000) : n.equals("size") ? 1 + RANDOM.nextInt(4) : n.startsWith("maxCrossbow") ? 25 : RANDOM.nextBoolean() ? 0 : RANDOM.nextInt(20);
               f.setInt(state, x);
               v = Integer.toString(x);
            } else if (t == boolean.class) {
               boolean x = RANDOM.nextInt(3) == 0;
               f.setBoolean(state, x);
               v = Boolean.toString(x);
            } else if (t == float[].class) {
               float[] a = (float[])f.get(state);
               StringBuilder s = new StringBuilder("[");
               for (int i = 0; i < a.length; i++) {
                  a[i] = between(-60, 60);
                  s.append(i > 0 ? "," : "").append(a[i]);
               }
               v = s.append("]").toString();
            } else if (t.isEnum() && !n.equals("pose") || t.isEnum() && t.getName().contains("Parrot")) {
               Object x = t.getEnumConstants()[RANDOM.nextInt(t.getEnumConstants().length)];
               f.set(state, x);
               v = "\"" + ((Enum<?>)x).name().toLowerCase(java.util.Locale.ROOT) + "\"";
            } else if (t == AnimationState.class) {
               AnimationState a = (AnimationState)f.get(state);
               if (RANDOM.nextInt(3) == 0) {
                  int from = (int)age - RANDOM.nextInt(20);
                  a.start(from);
                  v = Integer.toString(from);
               }
            } else if (t.getSimpleName().equals("Rotations")) {
               float x = between(-90, 90), y = between(-90, 90), z = between(-90, 90);
               f.set(state, t.getDeclaredConstructor(float.class, float.class, float.class).newInstance(x, y, z));
               v = "[" + x + "," + y + "," + z + "]";
            } else if (t.getSimpleName().equals("SwingDescription")) {
               InteractionHand hand = RANDOM.nextInt(4) == 0 ? InteractionHand.OFF_HAND : InteractionHand.MAIN_HAND;
               Constructor<?> k = t.getDeclaredConstructors()[0];
               k.setAccessible(true);
               Object[] a = new Object[k.getParameterCount()];
               for (int i = 0; i < a.length; i++) {
                  Class<?> p = k.getParameterTypes()[i];
                  a[i] = p == InteractionHand.class ? hand : p == SwingAnimation.class ? SwingAnimation.DEFAULT : p == int.class ? (Object)0 : p == boolean.class ? (Object)false : null;
               }
               f.set(state, k.newInstance(a));
               v = "\"" + hand.name().toLowerCase(java.util.Locale.ROOT) + "\"";
            }
            // an armour stand's `leftArmPose` hides the one of the class above
            if (n.equals("flightHistory")) {
               // the way a dragon came: 64 heights and yaws, the newest last
               Object history = f.get(state);
               Method record = java.util.Arrays.stream(t.getMethods()).filter(m -> m.getName().equals("record") && m.getParameterCount() == 2).findFirst().orElseThrow();
               StringBuilder s = new StringBuilder("[");
               float y = 70, yaw = between(-180, 180);
               for (int i = 0; i < 64; i++) {
                  y += between(-0.6, 0.6);
                  yaw += between(-6, 9);
                  record.invoke(history, y, yaw);
                  s.append(i > 0 ? "," : "").append("[").append(y).append(",").append(yaw).append("]");
               }
               v = s.append("]").toString();
            }
            if (v != null && !out.toString().contains("\"" + n + "\":")) {
               out.append(sep).append('"').append(n).append("\":").append(v);
               sep = ",";
            }
         }
      }
      try {
         // no blow under way: there is none to tell of
         if (state.getClass().getField("swingAnimation").getFloat(state) == 0) {
            state.getClass().getField("currentSwing").set(state, null);
         }
      } catch (NoSuchFieldException e) {
         // it has no arms
      }
   }

   static Map<String, ModelPart> children(ModelPart p) throws Exception {
      Field f = ModelPart.class.getDeclaredField("children");
      f.setAccessible(true);
      @SuppressWarnings("unchecked")
      Map<String, ModelPart> m = (Map<String, ModelPart>)f.get(p);
      return new TreeMap<>(m);
   }

   static void parts(String name, int parent, ModelPart p, List<String> out, boolean names) throws Exception {
      int me = out.size();
      Field skip = ModelPart.class.getDeclaredField("skipDraw");
      skip.setAccessible(true);
      out.add("[" + (names ? "\"" + name + "\"," + parent + "," : "") + p.x + "," + p.y + "," + p.z + "," + p.xRot + "," + p.yRot + "," + p.zRot + "," + p.xScale + "," + p.yScale + "," + p.zScale
         + "," + (p.visible ? 1 : 0) + "," + (skip.getBoolean(p) ? 1 : 0) + "]");
      for (Map.Entry<String, ModelPart> e : children(p).entrySet()) {
         parts(e.getKey(), me, e.getValue(), out, names);
      }
   }

   static String list(ModelPart p, boolean names) throws Exception {
      List<String> out = new ArrayList<>();
      parts("", -1, p, out, names);
      return "[" + String.join(",", out) + "]";
   }

   static Method method(Class<?> of, String name, int parameters) {
      for (Class<?> c = of; c != null; c = c.getSuperclass()) {
         for (Method m : c.getDeclaredMethods()) {
            if (m.getName().equals(name) && m.getParameterCount() == parameters && !m.isBridge() && !Modifier.isAbstract(m.getModifiers())) {
               m.setAccessible(true);
               return m;
            }
         }
      }
      throw new IllegalStateException(of + " has no " + name);
   }

   /**
    * How a living entity's renderer turns and sizes the model, without its place and the model's own height: the line of the list is
    * `@<class in snake case without Renderer>`. A renderer is made without its constructor, which needs a running client.
    */
   static void turns(String name, int states, PrintStream out) throws Exception {
      Class<?> type = Class.forName("net.minecraft.client.renderer.entity." + (name.equals("avatar") ? "player." : "") + java.util.Arrays.stream(name.split("_")).map(w -> w.substring(0, 1).toUpperCase() + w.substring(1)).collect(java.util.stream.Collectors.joining()) + "Renderer");
      Field f = sun.misc.Unsafe.class.getDeclaredField("theUnsafe");
      f.setAccessible(true);
      Object renderer = ((sun.misc.Unsafe)f.get(null)).allocateInstance(type);
      Method make = method(type, "createRenderState", 0), turn = method(type, "setupRotations", 4), size = method(type, "scale", 2);
      for (int i = 0; i < states; i++) {
         Object state = make.invoke(renderer);
         StringBuilder s = new StringBuilder();
         fill(state, s);
         net.minecraft.world.entity.Pose[] poses = net.minecraft.world.entity.Pose.values();
         Object pose = RANDOM.nextInt(4) == 0 ? net.minecraft.world.entity.Pose.SLEEPING : net.minecraft.world.entity.Pose.STANDING;
         state.getClass().getField("pose").set(state, pose);
         float height = between(0.5, 3), roll = RANDOM.nextInt(3) == 0 ? between(0, 33) : 0, dead = RANDOM.nextInt(4) == 0 ? between(1, 20) : 0;
         state.getClass().getField("boundingBoxHeight").setFloat(state, height);
         state.getClass().getField("deathTime").setFloat(state, dead);
         s.append(",\"height\":").append(height).append(",\"dead\":").append(dead).append(",\"sleeps\":").append(pose == net.minecraft.world.entity.Pose.SLEEPING);
         try {
            state.getClass().getField("rollTime").setFloat(state, roll);
            s.append(",\"rolls\":").append(roll);
         } catch (NoSuchFieldException e) {
            // only pandas roll
         }
         float scale = state.getClass().getField("scale").getFloat(state), body = state.getClass().getField("bodyRot").getFloat(state);
         com.mojang.blaze3d.vertex.PoseStack p = new com.mojang.blaze3d.vertex.PoseStack();
         p.scale(scale, scale, scale);
         turn.invoke(renderer, state, p, body, scale);
         p.scale(-1, -1, 1);
         size.invoke(renderer, state, p);
         org.joml.Matrix4f m = new org.joml.Matrix4f(p.last().pose());
         out.println("{\"renderer\":\"" + name + "\",\"state\":{" + s + "},\"matrix\":[" + m.m00() + "," + m.m10() + "," + m.m20() + "," + m.m30() + "," + m.m01() + "," + m.m11() + "," + m.m21() + "," + m.m31() + ","
            + m.m02() + "," + m.m12() + "," + m.m22() + "," + m.m32() + "]}");
      }
   }

   public static void main(String[] args) throws Exception {
      net.minecraft.SharedConstants.tryDetectVersion();
      net.minecraft.server.Bootstrap.bootStrap();
      Map<String, LayerDefinition> layers = new TreeMap<>();
      LayerDefinitions.createRoots().forEach((k, v) -> layers.put(k.model().getPath() + "#" + k.layer(), v));
      Map<String, Class<?>> classes = new TreeMap<>();
      String jar = Path.of(Model.class.getProtectionDomain().getCodeSource().getLocation().toURI()).toString();
      try (java.util.zip.ZipFile zip = new java.util.zip.ZipFile(jar)) {
         for (var e : java.util.Collections.list(zip.entries())) {
            if (e.getName().matches("net/minecraft/client/model/.*Model\\.class")) {
               Class<?> c = Class.forName(e.getName().replace('/', '.').replace(".class", ""), false, PoseTables.class.getClassLoader());
               classes.put(snake(c.getSimpleName().replaceAll("Model$", "")), c);
            }
         }
      }
      int states = args.length > 2 ? Integer.parseInt(args[2]) : 20;
      try (PrintStream out = new PrintStream(args[1])) {
         for (String line : Files.readAllLines(Path.of(args[0]))) {
            if (line.startsWith("@")) {
               try {
                  turns(line.substring(1), states, out);
               } catch (Throwable e) {
                  System.err.println("failed: " + line + ": " + (e instanceof InvocationTargetException x ? x.getCause() : e));
               }
               continue;
            }
            String[] w = line.split(" ");
            Class<?> type = classes.get(w[0]);
            LayerDefinition layer = layers.get(w[1]);
            if (type == null || layer == null) {
               System.err.println("skipped, not there: " + line);
               continue;
            }
            try {
               ModelPart part = layer.bakeRoot();
               String rest = list(part, true);
               @SuppressWarnings("unchecked")
               Model<Object> model = (Model<Object>)make(type, part);
               Class<?> of = stateOf(type);
               // some parts are hidden for good when the model is made
               Map<ModelPart, Boolean> shown = new java.util.IdentityHashMap<>();
               for (ModelPart p : part.getAllParts()) {
                  shown.put(p, p.visible);
               }
               for (int i = 0; i < states; i++) {
                  Constructor<?> k = of.getDeclaredConstructor();
                  k.setAccessible(true);
                  Object state = k.newInstance();
                  StringBuilder s = new StringBuilder();
                  fill(state, s);
                  shown.forEach((p, v) -> p.visible = v);
                  model.setupAnim(state);
                  out.println("{\"pose\":\"" + w[0] + "\",\"layer\":\"" + w[1] + "\",\"state\":{" + s + "}" + (i == 0 ? ",\"rest\":" + rest : "") + ",\"out\":" + list(part, false) + "}");
               }
            } catch (Throwable e) {
               Throwable t = e instanceof InvocationTargetException x ? x.getCause() : e;
               System.err.println("failed: " + line + ": " + t);
            }
         }
      }
   }
}
