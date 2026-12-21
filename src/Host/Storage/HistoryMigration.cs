using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.Data.Sqlite;
using ZstdSharp;

namespace Tcode.Host;

public sealed partial class ProfileStore
{
    private const int ChunkRows = 1024;
    private const int ChunkBytes = 4 * 1024 * 1024;
    private const long ReserveBytes = 2L * 1024 * 1024 * 1024;

    private sealed record Progress(long Moved, long Total, bool Waiting = false);
    private readonly SemaphoreSlim retrySpace = new(0, 1);
    private Progress? migration;
    private Task? moving;

    public JsonObject? StorageMigration => migration is { } progress ? new JsonObject
    {
        ["moved"] = progress.Moved, ["total"] = progress.Total, ["waiting_for_space"] = progress.Waiting
    } : null;

    public void RecheckSpace()
    {
        if (migration is { Waiting: true } && retrySpace.CurrentCount == 0) retrySpace.Release();
    }

    private static void SetMigrationVersion(SqliteCommand cmd, bool active)
    {
        cmd.CommandText = active ? "PRAGMA user_version=2" : "DELETE FROM history_import; PRAGMA user_version=1";
        cmd.ExecuteNonQuery();
    }

    private Progress? ReadProgress()
    {
        using var read = db.CreateCommand();
        read.CommandText = "SELECT sum(moved),sum(total) FROM history_import";
        using var row = read.ExecuteReader();
        if (!row.Read() || row.IsDBNull(0)) return null;
        return new(row.GetInt64(0), row.GetInt64(1));
    }

    private void ResumeMigration(LegacyReader reader)
    {
        using var read = db.CreateCommand();
        read.CommandText = "SELECT id,total,fingerprint FROM history_import WHERE moved < total";
        var pending = new Dictionary<string, LegacyReader.Source>(StringComparer.Ordinal);
        using (var rows = read.ExecuteReader())
            while (rows.Read())
            {
                var id = rows.GetString(0);
                if (!previous.ContainsKey(id)) throw new InvalidDataException($"Missing session {id} during migration.");
                pending.Add(id, new(rows.GetInt32(1), rows.GetFieldValue<byte[]>(2)));
            }
        if (pending.Count == 0) throw new InvalidDataException("Missing history migration cursors.");
        reader.Resume(pending);
    }

    private void PublishMigration(Progress? next)
    {
        if (migration == next) return;
        if (next == null) RecheckSpace();
        migration = next;
        host.Invalidate("storage_migration");
    }

    private void StartMigration()
    {
        if (migration != null) moving ??= MoveHistoryAsync();
    }

    private async Task MoveHistoryAsync()
    {
        using var stop = CancellationTokenSource.CreateLinkedTokenSource(finish.Token, host.Stopping);
        var cancel = stop.Token;
        try
        {
            var drive = new DriveInfo(Path.GetDirectoryName(db.DataSource)!);
            using var compressor = new Compressor(3);
            while (migration != null)
            {
                cancel.ThrowIfCancellationRequested();
                try
                {
                    long available = await Task.Run(() => drive.AvailableFreeSpace, cancel);
                    if (available >= ReserveBytes + ChunkBytes)
                    {
                        var result = await MoveChunkAsync(compressor, available, cancel);
                        if (result == MoveResult.Flush) await WriteAsync(cancel);
                        if (result != MoveResult.Wait) continue;
                    }
                }
                catch (SqliteException error) when (error.SqliteErrorCode == 13) { }
                if (migration == null) return;
                PublishMigration(migration with { Waiting = true });
                await retrySpace.WaitAsync(TimeSpan.FromMinutes(15), cancel);
            }
        }
        catch (OperationCanceledException) when (cancel.IsCancellationRequested) { }
        catch (Exception error)
        {
            host.Notify("error", Wire.Tag("persist_session", new JsonObject { ["error"] = error.Message }));
            Console.Error.WriteLine($"Cannot migrate the Tcode history: {error.Message}");
        }
    }

    private enum MoveResult { Copied, Flush, Wait }

    private async Task<MoveResult> MoveChunkAsync(Compressor compressor, long available, CancellationToken cancel)
    {
        await writing.WaitAsync(cancel);
        try
        {
            if (migration == null) return MoveResult.Copied;
            using var read = db.CreateCommand();
            read.CommandText = "SELECT id,moved,total FROM history_import WHERE moved < total ORDER BY id LIMIT 1";
            string id;
            int start, end;
            using (var row = read.ExecuteReader())
            {
                if (!row.Read()) throw new InvalidDataException("Missing history migration cursor.");
                id = row.GetString(0);
                start = row.GetInt32(1);
                end = row.GetInt32(2);
            }
            if (!host.Sessions.TryGetValue(id, out var session)) return MoveResult.Flush;
            var log = session.Records;
            var snapshot = previous[id];
            if (snapshot.Source != log || snapshot.Revision != log.Revision || log.Count < end) return MoveResult.Flush;
            var rows = new List<byte[]>();
            long size = 0;
            while (start + rows.Count < end && rows.Count < ChunkRows && size < ChunkBytes)
            {
                cancel.ThrowIfCancellationRequested();
                byte[] line = JsonSerializer.SerializeToUtf8Bytes(log[start + rows.Count]);
                size += line.Length;
                rows.Add(line);
            }
            if (size > available - ReserveBytes) return MoveResult.Wait;
            var progress = new Progress(migration.Moved + rows.Count, migration.Total);
            bool last = progress.Moved == progress.Total;
            await Task.Run(() => CopyRows(id, start, rows, last, compressor, cancel), cancel);
            PublishMigration(last ? null : progress);
            return MoveResult.Copied;
        }
        finally { writing.Release(); }
    }

    private void CopyRows(string id, int start, List<byte[]> rows, bool last, Compressor compressor, CancellationToken cancel)
    {
        using var transaction = db.BeginTransaction();
        using var cmd = db.CreateCommand();
        cmd.Transaction = transaction;
        cmd.CommandText = """
            INSERT INTO history(id,position,event) VALUES ($id,$position,$event)
            ON CONFLICT(id,position) DO NOTHING
            """;
        cmd.Parameters.AddWithValue("$id", id);
        var position = cmd.Parameters.Add("$position", SqliteType.Integer);
        var data = cmd.Parameters.Add("$event", SqliteType.Blob);
        foreach (var line in rows)
        {
            cancel.ThrowIfCancellationRequested();
            position.Value = start++;
            data.Value = compressor.Wrap(line).ToArray();
            cmd.ExecuteNonQuery();
        }
        if (last) SetMigrationVersion(cmd, false);
        else
        {
            cmd.CommandText = "UPDATE history_import SET moved=$position WHERE id=$id";
            position.Value = start;
            cmd.ExecuteNonQuery();
        }
        cancel.ThrowIfCancellationRequested();
        transaction.Commit();
    }
}
