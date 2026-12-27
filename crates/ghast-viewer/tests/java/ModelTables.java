import java.lang.invoke.MethodType;
import java.lang.reflect.Array;
import java.lang.reflect.Constructor;
import java.lang.reflect.Field;
import java.lang.reflect.Modifier;
import java.nio.file.Files;
import java.nio.file.Path;
import java.security.MessageDigest;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collection;
import java.util.Collections;
import java.util.HexFormat;
import java.util.IdentityHashMap;
import java.util.List;
import java.util.Set;
import java.util.TreeSet;

/**
 * Makes every entity model of a real 1.8.9, 1.12.2 or 1.16.5 client, writes its parts and all corners of its
 * boxes in the form `src/assets/entities/tests.rs` writes what the viewer's interpreter made of the same
 * classes, and prints the SHA-1 of it, which that test knows.
 *
 * Run with the client jar and the libraries of any newer client on the class path; the classes of the models are those of
 * the `pose` lines in `src/assets/entities/names-<version>.txt`, then come the names of the class of a part and of
 * its fields: place and angles, visible, children, boxes.
 * `java -Xverify:none -cp <client.jar>:<libraries> ModelTables.java <names> <these> [file to write to]`
 * 1.8.9: `bct cdefgh j m l`, 1.12.2: `brs cdefgh j m l`, 1.16.5: `dwn abcdef h n m`
 */
public class ModelTables {
   static final StringBuilder OUT = new StringBuilder();
   static Class<?> part;
   static String numbers, visible, children, boxes;

   static Object get(Object of, String name) throws Exception {
      Field f = part.getDeclaredField(name);
      f.setAccessible(true);
      return f.get(of);
   }

   /** The bits of a number, both zeros the same. */
   static String hex(Object v) {
      return " " + Integer.toHexString(Float.floatToIntBits(((Number)v).floatValue() + 0.0F));
   }

   static List<Field> fields(Class<?> of) {
      List<Field> all = new ArrayList<>();
      for (Class<?> c = of; c != null && c != Object.class; c = c.getSuperclass()) {
         for (Field f : c.getDeclaredFields()) {
            if (!Modifier.isStatic(f.getModifiers())) {
               f.setAccessible(true);
               all.add(f);
            }
         }
      }
      return all;
   }

   /** The parts in a value, in lists and arrays, and all below them. */
   static void find(Object v, Set<Object> found) throws Exception {
      if (part.isInstance(v)) {
         if (found.add(v)) {
            find(get(v, children), found);
         }
      } else if (v instanceof Object[] || v instanceof Collection) {
         for (Object e : v instanceof Object[] a ? Arrays.asList(a) : (Collection<?>)v) {
            find(e, found);
         }
      }
   }

   /** A field that holds an array of objects. */
   static Object array(Object of, boolean ofArrays) throws Exception {
      for (Field f : fields(of.getClass())) {
         Class<?> type = f.getType().getComponentType();
         if (type != null && fields(type).stream().anyMatch(e -> e.getType().isArray()) == ofArrays) {
            return f.get(of);
         }
      }
      throw new IllegalStateException(of.getClass().getName());
   }

   /** The corners of a box's sides with their places in the texture, in a fixed order. */
   static String box(Object box) throws Exception {
      TreeSet<String> corners = new TreeSet<>();
      Object sides = array(box, true);
      for (int i = 0; i < Array.getLength(sides); i++) {
         Object side = array(Array.get(sides, i), false);
         for (int k = 0; k < Array.getLength(side); k++) {
            Object corner = Array.get(side, k);
            StringBuilder at = new StringBuilder(), uv = new StringBuilder();
            for (Field f : fields(corner.getClass())) {
               if (f.getType().isPrimitive()) {
                  uv.append(hex(f.get(corner)));
               } else {
                  for (Field n : fields(f.getType()).subList(0, 3)) {
                     at.append(hex(n.get(f.get(corner))));
                  }
               }
            }
            corners.add("side" + at + uv + "\n");
         }
      }
      return "box\n" + String.join("", corners);
   }

   static String part(Object p) throws Exception {
      StringBuilder out = new StringBuilder("part");
      for (String name : numbers.split("")) {
         out.append(hex(get(p, name)));
      }
      Collection<?> below = (Collection<?>)get(p, children);
      out.append((boolean)get(p, visible) ? " 1 " : " 0 ").append(below == null ? 0 : below.size()).append('\n');
      for (Object box : (Collection<?>)get(p, boxes)) {
         out.append(box(box));
      }
      return out.toString();
   }

   static void model(Class<?> type, Constructor<?> make, int round) throws Exception {
      Object[] args = new Object[make.getParameterCount()];
      int ints = 0;
      for (int i = 0; i < args.length; i++) {
         Class<?> of = make.getParameterTypes()[i];
         args[i] = of == float.class ? (Object)(round * 0.5F)
            : of == boolean.class ? (Object)(round == 1)
            : of == int.class ? (Object)(ints++ % 2 == 0 || round == 1 ? 64 : 32)
            : null;
      }
      make.setAccessible(true);
      Object model = make.newInstance(args);
      Set<Object> parts = Collections.newSetFromMap(new IdentityHashMap<>());
      for (Field f : fields(type)) {
         find(f.get(model), parts);
      }
      List<String> texts = new ArrayList<>();
      for (Object p : parts) {
         texts.add(part(p));
      }
      Collections.sort(texts);
      OUT.append("model ").append(type.getName()).append(' ').append(descriptor(make)).append(' ').append(round).append('\n');
      texts.forEach(OUT::append);
   }

   static String descriptor(Constructor<?> c) {
      return MethodType.methodType(void.class, c.getParameterTypes()).toMethodDescriptorString();
   }

   public static void main(String[] args) throws Exception {
      part = Class.forName(args[1]);
      numbers = args[2];
      visible = args[3];
      children = args[4];
      boxes = args[5];
      TreeSet<String> classes = new TreeSet<>();
      for (String line : Files.readAllLines(Path.of(args[0]))) {
         if (line.startsWith("pose ")) {
            classes.add(line.split(" ")[1]);
         }
      }
      int count = 0;
      for (String name : classes) {
         Class<?> type = Class.forName(name);
         if (Modifier.isAbstract(type.getModifiers())) {
            continue;
         }
         List<Constructor<?>> make = new ArrayList<>(List.of(type.getDeclaredConstructors()));
         make.sort((a, b) -> descriptor(a).compareTo(descriptor(b)));
         for (Constructor<?> c : make) {
            for (int round = 0; round < 2; round++) {
               try {
                  model(type, c, round);
                  count++;
               } catch (Throwable e) {
                  System.err.println(name + " " + descriptor(c) + ": " + e + " " + e.getCause());
               }
            }
         }
      }
      if (args.length > 6) {
         Files.writeString(Path.of(args[6]), OUT);
      }
      byte[] sum = MessageDigest.getInstance("SHA-1").digest(OUT.toString().getBytes("UTF-8"));
      System.out.println(count + " models " + HexFormat.of().formatHex(sum));
   }
}
