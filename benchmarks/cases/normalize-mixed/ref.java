// What a careful Java programmer writes to normalize: `java.text.Normalizer`
// in each of the four forms. The inputs are built once and indexed, as the
// TypeScript does, so the normalization is measured and the concatenation is
// not.
import java.text.Normalizer;

final class Ref extends Bench.Work {
    // `volatile` so the strings are not compile-time constants.
    private static volatile double seed = 3;

    static int convert(int seed) {
        String base = "Cafe\u0301 \u1E9B\u0323 \uD55C\uAD6D\uC5B4 \u1100\u1161\u11A8 \u6F22\u5B57 \u03B1\u0301\u0345 \uFB01\uFF21\u2460 q\u0307\u0323 \u00C5\u2ADC\u0958\u2126 " + Integer.toString(seed);
        String[] inputs = new String[16];
        for (int i = 0; i < 16; i++) {
            inputs[i] = base + Integer.toString(i);
        }

        int total = 0;
        for (int round = 0; round < 64; round++) {
            String s = inputs[round % 16];
            String nfc = Normalizer.normalize(s, Normalizer.Form.NFC);
            String nfd = Normalizer.normalize(s, Normalizer.Form.NFD);
            String nfkc = Normalizer.normalize(s, Normalizer.Form.NFKC);
            String nfkd = Normalizer.normalize(s, Normalizer.Form.NFKD);
            total = total + nfc.length() + nfd.length() + nfkc.length() + nfkd.length();
            total = total + nfc.charAt(nfc.length() - 1) + nfd.charAt(1);
            total = total + nfkc.charAt(nfkc.length() - 1) + nfkd.charAt(1);
        }
        return total;
    }

    @Override public double run() {
        return convert((int) seed);
    }
}
