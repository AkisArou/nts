import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.file.Files;
import java.nio.file.Paths;

import nts.rt.NtsNormalize;
import nts.rt.NtsNormalizeCompat;
import nts.rt.NtsRuntime;

/**
 * The JVM's normalizer against the compiler's reference
 * ({@code nts_unicode::normalization::agreement}, which documents the corpus
 * and the lines printed), through the runtime's public entry points: the
 * named forms for the cases file, the form chosen at run time for the
 * generated inputs.
 *
 * <p>{@code --load <mode>} instead makes the calls a program of that kind makes
 * and prints nothing, so the test can read which classes the JVM loaded.
 */
public final class NormalizeProbe {
    private static final int BASIS = 0x811c9dc5;
    private static final int PRIME = 0x01000193;
    private static final int[] DIGESTS = new int[4];
    private static final StringBuilder OUT = new StringBuilder();
    /** Results equal to their input that were nevertheless a fresh string. */
    private static int copies;

    private NormalizeProbe() {}

    private static String named(String s, int form) {
        switch (form) {
            case 0: return NtsNormalize.nfc(s);
            case 1: return NtsNormalize.nfd(s);
            case 2: return NtsNormalizeCompat.nfkc(s);
            default: return NtsNormalizeCompat.nfkd(s);
        }
    }

    private static void run(String source) {
        for (int form = 0; form < 4; form++) {
            String result = NtsNormalizeCompat.normalize(source, form);
            if (result != source && result.equals(source)) {
                copies++;
            }
            int h = DIGESTS[form];
            for (int i = 0; i < result.length(); i++) {
                h = (h ^ result.charAt(i)) * PRIME;
            }
            DIGESTS[form] = (h ^ (0x10000 + result.length())) * PRIME;
        }
    }

    private static void flush(String group, int block) {
        for (int form = 0; form < 4; form++) {
            OUT.append(group).append(' ').append(block).append(' ').append(form).append(' ')
                .append(String.format("%08x", DIGESTS[form])).append('\n');
            DIGESTS[form] = BASIS;
        }
    }

    private static void generated() {
        java.util.Arrays.fill(DIGESTS, BASIS);
        StringBuilder units = new StringBuilder();
        for (int cp = 0; cp < 0x110000; cp++) {
            units.setLength(0);
            run(units.appendCodePoint(cp).toString());
            if ((cp & 4095) == 4095) {
                flush("alone", cp >> 12);
            }
        }
        for (int cp = 0; cp < 0x110000; cp++) {
            units.setLength(0);
            units.append('a').appendCodePoint(cp).append('\u0301').append('\u0323');
            run(units.toString());
            if ((cp & 4095) == 4095) {
                flush("framed", cp >> 12);
            }
        }
        for (int start = 0; start < 0x110000; start += 32) {
            units.setLength(0);
            for (int cp = start; cp < start + 32; cp++) {
                units.appendCodePoint(cp);
            }
            run(units.toString());
            if (((start + 32) & 4095) == 0) {
                flush("runs", start >> 12);
            }
        }
    }

    private static String read(ByteBuffer in) {
        int length = in.getInt();
        char[] units = new char[length];
        for (int i = 0; i < length; i++) {
            units[i] = in.getChar();
        }
        return new String(units);
    }

    private static void cases(String path) throws IOException {
        ByteBuffer in = ByteBuffer.wrap(Files.readAllBytes(Paths.get(path))).order(ByteOrder.LITTLE_ENDIAN);
        int count = 0;
        while (in.hasRemaining()) {
            String source = read(in);
            for (int form = 0; form < 4; form++) {
                String expected = read(in);
                String result = named(source, form);
                if (!result.equals(expected)) {
                    OUT.append("case ").append(count).append(" form ").append(form).append(" disagrees\n");
                } else if (result != source && result.equals(source)) {
                    OUT.append("case ").append(count).append(" form ").append(form)
                        .append(" copies an unchanged input\n");
                }
            }
            count++;
        }
        OUT.append("cases ").append(count).append('\n');
    }

    private static void load(String mode) {
        // Every mode runs the runtime, so the log shows it loaded.
        if (NtsRuntime.strNormalizationForm("NFKD") != 3) {
            throw new AssertionError("NFKD");
        }
        switch (mode) {
            case "none":
                break;
            case "ascii":
                named("plain text", 0);
                named("plain text", 1);
                named("plain text", 2);
                named("plain text", 3);
                break;
            case "canonical":
                named("e\u0301", 0);
                named("\u00e9", 1);
                break;
            case "compatibility":
                named("\ufb01", 2);
                break;
            default:
                throw new AssertionError(mode);
        }
    }

    public static void main(String[] args) throws IOException {
        if (args.length == 2 && args[0].equals("--load")) {
            load(args[1]);
            return;
        }
        if (NtsRuntime.strNormalizationForm("NFKD") != 3 || NtsRuntime.strNormalizationForm("NFC1") != -1) {
            throw new AssertionError("strNormalizationForm");
        }
        cases(args[0]);
        generated();
        if (copies != 0) {
            OUT.append("copies ").append(copies).append('\n');
        }
        System.out.print(OUT);
    }
}
