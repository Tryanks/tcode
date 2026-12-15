namespace Tryanks.Fuju.Web;

internal sealed partial class WebPopup
{
    private bool presentingFrame;

    // Tryanks.Fuju.Web preview.6 can report OnClosed synchronously while Fuju
    // preview.18 is flushing a frame. WindowHost still needs its root for layout.
    private void PresentFrame(TimeSpan time)
    {
        presentingFrame = true;
        try { _events.OnFrame(time); }
        finally
        {
            presentingFrame = false;
            if (_closed) _events.OnClosed();
        }
    }
}
