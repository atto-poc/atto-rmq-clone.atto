package dev.oreslang;
/** Carrier-only compile shim for the language identifier used by
 * IsolatePolicy; no guest parser or Truffle compiler is supplied.
 * This file is NEVER treated as a source-org blob mirror. */
public final class OresLanguage {
    public static final String ID = "ores";
    private OresLanguage() { }
}
