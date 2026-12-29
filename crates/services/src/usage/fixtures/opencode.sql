CREATE TABLE session (id TEXT PRIMARY KEY, directory TEXT, time_created INTEGER);
CREATE TABLE message (id TEXT PRIMARY KEY, session_id TEXT, time_created INTEGER, data TEXT);
CREATE TABLE session_v2 (id TEXT PRIMARY KEY, directory TEXT, time_created INTEGER);
CREATE TABLE session_message (id TEXT PRIMARY KEY, session_id TEXT, type TEXT, seq INTEGER, time_created INTEGER, data TEXT);

INSERT INTO session VALUES ('old','/project',1767312000000);
INSERT INTO session_v2 VALUES ('old','/project',1767312000000),('parent','/project',1767312100000),('fork','/project',1767312227487),('switched','/project',1767312300000);
INSERT INTO message VALUES ('a','old',1767312001000,
    '{"role":"assistant","cost":0,"tokens":{"total":13589,"input":13537,"output":31,"reasoning":21,"cache":{"write":0,"read":0}},"modelID":"big-pickle","providerID":"opencode","time":{"created":1767312001000,"completed":1767312005991}}');
INSERT INTO session_message VALUES
    ('a','old','assistant',1,1767312001000,
    '{"model":{"providerID":"opencode","id":"big-pickle","variant":"default"},"cost":0,"tokens":{"input":13537,"output":31,"reasoning":21,"cache":{"read":0,"write":0}},"time":{"created":1767312001000,"completed":1767312005992}}'),
    ('b','parent','compaction',23,1767312120000,
    '{"model":{"id":"deepseek-v4.1-flash-free","providerID":"opencode","variant":"low"},"cost":0,"tokens":{"input":686,"output":135,"reasoning":0,"cache":{"read":9600,"write":0}},"time":{"created":1767312120000}}'),
    ('c','parent','assistant',5,1767312200000,
    '{"model":{"id":"deepseek-v4.1-flash-free","providerID":"opencode","variant":"low"},"cost":0,"tokens":{"input":107,"output":93,"reasoning":0,"cache":{"read":9600,"write":0}},"time":{"created":1767312200000}}'),
    ('d','fork','assistant',5,1767312200000,
    '{"model":{"id":"deepseek-v4.1-flash-free","providerID":"opencode","variant":"low"},"cost":0,"tokens":{"input":107,"output":93,"reasoning":0,"cache":{"read":9600,"write":0}},"time":{"created":1767312200000}}'),
    ('e','switched','assistant',17,1767312310000,
    '{"model":{"id":"iceman-free","providerID":"opencode"},"tokens":{"input":308,"output":12,"reasoning":15,"cache":{"read":8192,"write":0}},"cost":0,"time":{"created":1767312310000,"completed":1767312313303}}'),
    ('f','switched','location-switched',25,1767312313304,
    '{"time":{"created":1767312313304},"location":{"directory":"/project"},"previous":{"location":{"directory":"/previous"}}}');
