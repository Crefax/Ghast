import java.io.PrintStream;
import java.lang.reflect.Field;
import java.lang.reflect.Modifier;
import java.net.URI;
import java.nio.file.FileSystem;
import java.nio.file.FileSystems;
import java.nio.file.Files;
import java.nio.file.Path;
import java.security.MessageDigest;
import java.util.Collection;
import java.util.HexFormat;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import java.util.TreeSet;
import java.util.stream.Stream;
import net.minecraft.client.animation.AnimationChannel;
import net.minecraft.client.animation.AnimationDefinition;
import net.minecraft.client.model.geom.LayerDefinitions;
import net.minecraft.client.model.geom.PartPose;
import net.minecraft.client.model.geom.builders.LayerDefinition;
import net.minecraft.client.model.geom.builders.MeshDefinition;
import net.minecraft.client.model.geom.builders.PartDefinition;
import org.joml.Vector3fc;

/**
 * Writes the model layers and keyframe animations of a real 26.x client in the form
 * `src/assets/entities/tests.rs` writes what the viewer read out of the jar, and prints the SHA-1 of it, which that test knows.
 *
 * Run with the client jar and its libraries on the class path:
 * `java -cp <client.jar>:<libraries> EntityTables.java <client.jar> [file to write to]`
 */
public class EntityTables {
   static final StringBuilder OUT = new StringBuilder();

   static Object get(Object of, String name) throws Exception {
      Field f = of.getClass().getDeclaredField(name);
      f.setAccessible(true);
      return f.get(of);
   }

   static Object getOr(Object of, String name, String other) throws Exception {
      try {
         return get(of, name);
      } catch (NoSuchFieldException e) {
         return get(of, other);
      }
   }

   /** The bits of floats, both zeros the same. */
   static void floats(Object... values) {
      for (Object v : values) {
         OUT.append(' ').append(Integer.toHexString(Float.floatToIntBits(((Number)v).floatValue() + 0.0F)));
      }
   }

   static void vector(Object v) {
      Vector3fc a = (Vector3fc)v;
      floats(a.x(), a.y(), a.z());
   }

   static void part(String path, PartDefinition part) throws Exception {
      PartPose p = (PartPose)get(part, "partPose");
      OUT.append("part ").append(path);
      floats(p.x(), p.y(), p.z(), p.xRot(), p.yRot(), p.zRot(), p.xScale(), p.yScale(), p.zScale());
      OUT.append('\n');
      for (Object c : (List<?>)get(part, "cubes")) {
         OUT.append("cube");
         Object uv = get(c, "texCoord"), scale = get(c, "texScale"), grow = get(c, "grow");
         floats(get(uv, "u"), get(uv, "v"));
         vector(get(c, "origin"));
         vector(get(c, "dimensions"));
         floats(get(grow, "growX"), get(grow, "growY"), get(grow, "growZ"), get(scale, "u"), get(scale, "v"));
         int sides = 0;
         for (Object side : (Collection<?>)get(c, "visibleFaces")) {
            sides |= 1 << ((Enum<?>)side).ordinal();
         }
         OUT.append(' ').append((boolean)get(c, "mirror") ? 1 : 0).append(' ').append(sides).append('\n');
      }
      Map<String, PartDefinition> children = new TreeMap<>();
      for (Map.Entry<String, PartDefinition> e : part.getChildren()) {
         children.put(e.getKey(), e.getValue());
      }
      for (Map.Entry<String, PartDefinition> e : children.entrySet()) {
         part(path + "/" + e.getKey(), e.getValue());
      }
   }

   static void layers() throws Exception {
      Map<String, LayerDefinition> all = new TreeMap<>();
      LayerDefinitions.createRoots().forEach((k, v) -> all.put(k.model().getPath() + "#" + k.layer(), v));
      for (Map.Entry<String, LayerDefinition> e : all.entrySet()) {
         Object material = get(e.getValue(), "material");
         OUT.append("layer ").append(e.getKey()).append(' ').append(get(material, "xTexSize")).append(' ').append(get(material, "yTexSize")).append('\n');
         part("", ((MeshDefinition)get(e.getValue(), "mesh")).getRoot());
      }
   }

   static void animation(String name, AnimationDefinition a) throws Exception {
      OUT.append("clip ").append(name);
      floats(a.lengthInSeconds());
      OUT.append(' ').append(a.looping() ? 1 : 0).append('\n');
      for (Map.Entry<String, List<AnimationChannel>> bone : new TreeMap<>(a.boneAnimations()).entrySet()) {
         for (AnimationChannel channel : bone.getValue()) {
            Object target = channel.target();
            String of = target == AnimationChannel.Targets.POSITION ? "at" : target == AnimationChannel.Targets.ROTATION ? "rot" : "scale";
            OUT.append("channel ").append(bone.getKey()).append(' ').append(of).append('\n');
            for (Object frame : channel.keyframes()) {
               OUT.append("frame");
               floats(get(frame, "timestamp"));
               vector(getOr(frame, "preTarget", "target"));
               vector(getOr(frame, "postTarget", "target"));
               OUT.append(' ').append(get(frame, "interpolation") == AnimationChannel.Interpolations.CATMULLROM ? 1 : 0).append('\n');
            }
         }
      }
   }

   static void animations(Path jar) throws Exception {
      String folder = "net/minecraft/client/animation/definitions/";
      TreeSet<String> classes = new TreeSet<>();
      try (FileSystem zip = FileSystems.newFileSystem(URI.create("jar:" + jar.toUri()), Map.of()); Stream<Path> files = Files.list(zip.getPath(folder))) {
         files.map(f -> f.getFileName().toString()).filter(f -> f.endsWith("Animation.class")).forEach(f -> classes.add(f.replace(".class", "")));
      }
      Map<String, AnimationDefinition> all = new TreeMap<>();
      for (String name : classes) {
         for (Field f : Class.forName((folder + name).replace('/', '.')).getDeclaredFields()) {
            if (Modifier.isStatic(f.getModifiers()) && f.getType() == AnimationDefinition.class) {
               f.setAccessible(true);
               String of = name.replace("Animation", "").replaceAll("(?<!^)([A-Z])", "_$1");
               all.put((of + "." + f.getName()).toLowerCase(java.util.Locale.ROOT), (AnimationDefinition)f.get(null));
            }
         }
      }
      for (Map.Entry<String, AnimationDefinition> e : all.entrySet()) {
         animation(e.getKey(), e.getValue());
      }
   }

   public static void main(String[] args) throws Exception {
      PrintStream out = System.out;
      net.minecraft.SharedConstants.tryDetectVersion();
      net.minecraft.server.Bootstrap.bootStrap();
      layers();
      animations(Path.of(args[0]).toAbsolutePath());
      byte[] text = OUT.toString().getBytes("UTF-8");
      out.println(HexFormat.of().formatHex(MessageDigest.getInstance("SHA-1").digest(text)));
      if (args.length > 1) {
         Files.write(Path.of(args[1]), text);
      }
      out.flush();
      Runtime.getRuntime().halt(0);
   }
}
