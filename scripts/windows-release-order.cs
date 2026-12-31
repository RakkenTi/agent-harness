// Numeric ordering is separate from authorization. A future series can have
// a lower display version. This installer only accepts series one.
using System;

public static class SetupVersions
{
    static Version Parse(string text)
    {
        Version version;
        if (!Version.TryParse(text, out version) || version.Build < 0 ||
            version.Revision >= 0 || version.Major > 65535 || version.Minor > 65535 ||
            version.Build > 65535 || version.ToString(3) != text)
            throw new InvalidOperationException("Expected a canonical Windows release version.");
        return version;
    }

    public static int Compare(uint series, string version, uint otherSeries, string otherVersion)
    {
        var left = Parse(version);
        var right = Parse(otherVersion);
        return series == otherSeries ? left.CompareTo(right) : series.CompareTo(otherSeries);
    }

    public static bool SameSeriesReceipt(uint fromSeries, uint toSeries, string baseline,
                                      string previous, string target)
    {
        return fromSeries == 1 && toSeries == 1 &&
            Compare(toSeries, target, 1, baseline) > 0 &&
            previous != null && Compare(toSeries, target, fromSeries, previous) > 0;
    }
}
