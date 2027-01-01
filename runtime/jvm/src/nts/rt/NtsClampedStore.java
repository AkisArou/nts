package nts.rt;

/** Indexed stores into clamped views after the compiler has converted the value. */
public final class NtsClampedStore {
    private NtsClampedStore() {}

    public static int toUint8Clamp(double value) {
        return NtsView.clamp(value);
    }

    public static void storeByte(NtsViewU8C view, int index, int value) {
        view.buffer.bytes[NtsView.atInt(view, index)] = (byte) value;
    }

    public static void storeProvedByte(NtsViewU8C view, int index, int value) {
        view.buffer.bytes[NtsView.atProved(view, index)] = (byte) value;
    }
}
