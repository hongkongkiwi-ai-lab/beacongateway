CREATE TABLE IF NOT EXISTS gateway_events (
    seq INTEGER PRIMARY KEY,
    at INTEGER NOT NULL,
    actor TEXT NOT NULL,
    credential TEXT NOT NULL,
    action TEXT NOT NULL,
    server TEXT NOT NULL,
    outcome TEXT NOT NULL
);
CREATE TRIGGER IF NOT EXISTS trim_gateway_events AFTER INSERT ON gateway_events
BEGIN
    DELETE FROM gateway_events WHERE seq <= NEW.seq - 5000;
END;
