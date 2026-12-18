//! Sentences of the filter editor.

messages! {
    /// F bus latency.
    app_f_bus_latency = "app-filters.bus-latency": "Adds {ms}; this mix is that much later than the picture.", ms: Detail;
    /// F flat.
    app_f_flat = "app-filters.flat": "flat";
    /// F range.
    app_f_range = "app-filters.range": "from {low} dB to {high} dB", low: Detail, high: Detail;
    /// F ms.
    app_f_ms = "app-filters.ms": "{ms} ms", ms: Detail;
    /// F uncompensated.
    app_f_uncompensated = "app-filters.uncompensated": "Adds {ms}; {rest} could not be compensated.", ms: Detail, rest: Detail;
    /// F compensated.
    app_f_compensated = "app-filters.compensated": "Adds {ms}, compensated.", ms: Detail;
    /// F sharp.
    app_f_sharp = "app-filters.sharp": "Stays sharp up to {n}× here.", n: Detail;
    /// F mix later.
    app_f_mix_later = "app-filters.mix-later": "This mix is {ms} later than the picture: its filters' delay is not made up for.", ms: Detail;
}
