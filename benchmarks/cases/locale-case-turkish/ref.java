// What a careful Java programmer writes for Turkish case conversion: the
// conversions of `String`, given the locale.
//
// The inputs are built once and indexed, as the TypeScript does, so the
// conversion is measured and the concatenation is not.
import java.util.Locale;

final class Ref extends Bench.Work {
    // `volatile` so the strings are not compile-time constants.
    private static volatile double seed = 3;
    private static final Locale TURKISH = new Locale("tr");

    static int convert(int seed) {
        String base = "Isparta İzmir Diyarbakır ılık iğne ŞIŞLI çiçek Kırıkkale " + Integer.toString(seed);
        String[] inputs = new String[16];
        for (int i = 0; i < 16; i++) {
            inputs[i] = base + Integer.toString(i);
        }

        int total = 0;
        for (int round = 0; round < 64; round++) {
            String s = inputs[round % 16];
            String lower = s.toLowerCase(TURKISH);
            String upper = s.toUpperCase(TURKISH);
            total = total + lower.length() + upper.length();
            total = total + lower.charAt(0) + upper.charAt(6);
        }
        return total;
    }

    @Override public double run() {
        return convert((int) seed);
    }
}
