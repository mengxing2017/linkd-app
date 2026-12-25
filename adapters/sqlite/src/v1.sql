CREATE TABLE local_settings (
    settings_id INTEGER PRIMARY KEY CHECK (settings_id = 1),
    receive_enabled INTEGER NOT NULL CHECK (receive_enabled IN (0, 1))
);

CREATE TABLE ui_preferences (
    preferences_id INTEGER PRIMARY KEY CHECK (preferences_id = 1),
    peer_position TEXT NOT NULL CHECK (peer_position IN ('left', 'right'))
);

INSERT INTO local_settings (settings_id, receive_enabled) VALUES (1, 0);
INSERT INTO ui_preferences (preferences_id, peer_position) VALUES (1, 'right');
