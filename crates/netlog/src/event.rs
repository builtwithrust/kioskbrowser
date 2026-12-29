/// The browser events the log is made from. `Network.dataReceived` is left out on purpose: one per chunk.
pub const NAMES: &[&str] = &[
    "Network.requestWillBeSent",
    "Network.requestWillBeSentExtraInfo",
    "Network.requestServedFromCache",
    "Network.responseReceived",
    "Network.responseReceivedExtraInfo",
    "Network.loadingFinished",
    "Network.loadingFailed",
    "Network.webSocketCreated",
    "Network.webSocketWillSendHandshakeRequest",
    "Network.webSocketHandshakeResponseReceived",
    "Network.webSocketClosed",
    "Network.webSocketFrameError",
    "Network.webSocketFrameSent",
    "Network.webSocketFrameReceived",
    "Network.eventSourceMessageReceived",
];

/// One browser event as it arrived. The window's thread makes these and does nothing else with them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawEvent {
    /// The protocol's name for it, e.g. `Network.requestWillBeSent`.
    pub name: &'static str,
    /// Empty for the page itself; set for a frame from another site or a worker.
    pub session: String,
    /// The event's parameters, unparsed.
    pub json: String,
}
