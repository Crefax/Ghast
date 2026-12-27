import java.util.ArrayList;
import java.util.EnumMap;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Random;
import java.util.Set;
import java.util.function.Function;
import java.util.function.UnaryOperator;
import java.util.stream.Collectors;

/**
 * What the tests of the interpreter run; the class files beside it are made of this file by
 * `javac --release 21 -g:none Sample.java`. `main` prints what each method gives in a real machine.
 */
public class Sample {
   enum Side {
      TOP(1),
      BOTTOM(-1) {
         @Override
         int twice() {
            return -20;
         }
      },
      LEFT(3);

      static final Map<String, Side> BY_NAME = new HashMap<>();
      final int step;

      Side(int step) {
         this.step = step;
      }

      int twice() {
         return this.step * 2;
      }

      static {
         for (Side side : values()) {
            BY_NAME.put(side.name(), side);
         }
      }
   }

   record Box(float x, float y, String name) {
      Box moved(float by) {
         return new Box(this.x + by, this.y - by, this.name);
      }
   }

   interface Shape {
      float area();

      default float scaled(float by) {
         return this.area() * by;
      }
   }

   static class Square implements Shape {
      private final float side;

      Square(float side) {
         this.side = side;
      }

      @Override
      public float area() {
         return this.side * this.side;
      }
   }

   static class Cube extends Square {
      private final float side;

      Cube(float side) {
         super(side + 1.0F);
         this.side = side;
      }

      @Override
      public float area() {
         return super.area() + this.side;
      }
   }

   static final int[] SQUARES = new int[8];
   static long calls;

   static {
      for (int i = 0; i < SQUARES.length; i++) {
         SQUARES[i] = i * i;
      }
   }

   static String numbers() {
      calls += 5L;
      long big = (calls << 40) / 7L ^ 0x55L;
      double d = Math.sqrt(2.0) * 3 - (float)1.1;
      float f = (float)(d * 1.0E-3) % 0.001F;
      int i = (int)big >>> 5 | SQUARES[7] & 0xF;
      byte b = (byte)300;
      char c = (char)(65 + b % 5);
      return big + " " + d + " " + f + " " + i + " " + b + " " + c + " " + (short)70000 + " " + (big > 5L) + " " + -7 / 2 + " " + -7 % 3
         + " " + (int)Float.NaN + " " + (0.0F / 0.0F < 1.0F) + " " + (long)1.0E30;
   }

   static String enums() {
      StringBuilder out = new StringBuilder();
      Map<Side, Integer> steps = new EnumMap<>(Side.class);
      for (Side side : Side.values()) {
         steps.put(side, switch (side) {
            case TOP -> 10;
            case LEFT -> 30 + side.ordinal();
            default -> side.twice();
         });
      }
      steps.forEach((side, step) -> out.append(side).append('=').append(step).append(';'));
      return out.append(Side.BY_NAME.get("LEFT").step).append(Side.valueOf("TOP").twice()).toString();
   }

   static String objects() {
      Map<Box, String> names = new HashMap<>();
      names.put(new Box(1.0F, 2.0F, "a"), "first");
      Box same = new Box(0.5F, 2.5F, "a").moved(0.5F);
      Shape[] shapes = {new Square(3.0F), new Cube(2.0F), () -> 0.25F};
      float sum = 0.0F;
      for (Shape shape : shapes) {
         sum += shape.scaled(2.0F) + (shape instanceof Cube ? 100 : 0);
      }
      return names.get(same) + " " + same.equals(new Box(1.0F, 2.0F, "b")) + " " + sum;
   }

   static String functions() {
      UnaryOperator<String> twice = s -> s + s;
      Function<String, Integer> length = twice.andThen(String::length);
      List<Box> boxes = new ArrayList<>(List.of(new Box(1, 2, "x"), new Box(3, 4, "yy")));
      boxes.addAll(boxes.stream().map(b -> b.moved(1)).filter(b -> b.x() > 2.0F).toList());
      Map<String, Float> byName = boxes.stream().collect(Collectors.toMap(Box::name, Box::x, (a, b) -> b));
      return length.apply("abc") + " " + boxes.size() + " " + byName.get("yy") + " " + Set.of(1, 2).contains(2) + " " + String.format("%s-%s", "p", 4);
   }

   static String random() {
      Random random = new Random(1660L);
      return random.nextInt(7) + " " + random.nextInt(8) + " " + random.nextInt() + " " + random.nextFloat();
   }

   static int longSwitch(int key) {
      return switch (key) {
         case -1000 -> 1;
         case 5 -> 2;
         case 70000 -> 3;
         default -> 4;
      };
   }

   static int[][] table(int rows) {
      int[][] table = new int[rows][3];
      table[rows - 1][2] = longSwitch(70000) + longSwitch(5) * 10 + longSwitch(6) * 100;
      return table;
   }

   /** Without the entity it has to ask, no loop may be endless. */
   static String unknown(Object entity) {
      int count = 0;
      while (entity.hashCode() < 180) {
         count++;
      }
      return "done";
   }

   static int endless() {
      int i = 0;
      while (true) {
         i++;
      }
   }

   static int deep(int i) {
      return deep(i + 1) + 1;
   }

   static Object greedy() {
      List<Object> all = new ArrayList<>();
      while (true) {
         all.add(new long[1 << 20]);
      }
   }

   static void fails() {
      throw new IllegalStateException("no");
   }

   public static void main(String[] args) {
      System.out.println(numbers());
      System.out.println(enums());
      System.out.println(objects());
      System.out.println(functions());
      System.out.println(random());
      System.out.println(table(2)[1][2]);
   }
}
