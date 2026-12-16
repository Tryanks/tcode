using Microsoft.Data.Sqlite;

namespace Tcode.Traverse;

internal sealed class PacketStore : IDisposable
{
    private readonly Lock gate = new();
    private readonly SqliteConnection db;

    internal PacketStore(string directory, long cutoff)
    {
        string connection = new SqliteConnectionStringBuilder
        {
            DataSource = Path.Combine(directory, "pkarr.db"),
            Mode = SqliteOpenMode.ReadWriteCreate, Pooling = false
        }.ToString();
        db = new SqliteConnection(connection);
        try
        {
            db.Open();
            using var init = db.CreateCommand();
            init.CommandText = """
                PRAGMA journal_mode = WAL;
                CREATE TABLE IF NOT EXISTS records (
                    id TEXT NOT NULL PRIMARY KEY,
                    payload BLOB NOT NULL,
                    updated INTEGER NOT NULL
                ) WITHOUT ROWID;
                CREATE INDEX IF NOT EXISTS records_updated ON records(updated);
                """;
            init.ExecuteNonQuery();
            init.CommandText = "PRAGMA user_version";
            var version = (long)init.ExecuteScalar()!;
            if (version > 1) throw new InvalidDataException("Unsupported Traverse database format.");
            if (version == 1) return;
            using var transaction = db.BeginTransaction();
            var previous = Path.Combine(directory, "pkarr.redb");
            if (File.Exists(previous))
                LegacyPkarr.Import(previous, cutoff, (id, payload, time) => Put(id, payload, time, transaction));
            init.Transaction = transaction;
            init.CommandText = "PRAGMA user_version = 1";
            init.ExecuteNonQuery();
            transaction.Commit();
        }
        catch
        {
            db.Dispose();
            throw;
        }
    }

    internal bool Put(string id, byte[] payload, long now, SqliteTransaction? transaction = null)
    {
        lock (gate)
        {
            using var write = db.CreateCommand();
            write.Transaction = transaction;
            write.CommandText = """
                INSERT INTO records (id, payload, updated) VALUES ($id, $payload, $now)
                ON CONFLICT(id) DO UPDATE SET payload=excluded.payload, updated=excluded.updated
                WHERE substr(excluded.payload, 65) > substr(records.payload, 65)
                """;
            write.Parameters.AddWithValue("$id", id);
            write.Parameters.AddWithValue("$payload", payload);
            write.Parameters.AddWithValue("$now", now);
            return write.ExecuteNonQuery() == 1;
        }
    }

    internal byte[]? Get(string id)
    {
        lock (gate)
        {
            using var read = db.CreateCommand();
            read.CommandText = "SELECT payload FROM records WHERE id=$id";
            read.Parameters.AddWithValue("$id", id);
            return read.ExecuteScalar() as byte[];
        }
    }

    internal int Evict(long cutoff)
    {
        lock (gate)
        {
            using var remove = db.CreateCommand();
            remove.CommandText = "DELETE FROM records WHERE updated < $cutoff";
            remove.Parameters.AddWithValue("$cutoff", cutoff);
            return remove.ExecuteNonQuery();
        }
    }

    public void Dispose() => db.Dispose();
}
