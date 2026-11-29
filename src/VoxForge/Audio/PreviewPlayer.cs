using NAudio.Wave;

namespace VoxForge.Audio;

/// <summary>
/// Plays a sound file on the default Windows output (your headphones), outside the voice engine,
/// so sounds found online can be heard before they are added to a board.
/// </summary>
public sealed class PreviewPlayer : IDisposable
{
    private WaveOutEvent? output;
    private AudioFileReader? reader;

    /// <summary>Raised on the UI thread's synchronisation context when playback ends or is stopped.</summary>
    public event Action? Finished;

    public void Play(string file, float volume)
    {
        Stop();
        reader = new AudioFileReader(file) { Volume = Math.Clamp(volume, 0f, 1.5f) };
        output = new WaveOutEvent { DesiredLatency = 120 };
        output.PlaybackStopped += OnStopped;
        output.Init(reader);
        output.Play();
    }

    public void Stop()
    {
        if (output is not null)
        {
            output.PlaybackStopped -= OnStopped;
            try { output.Stop(); } catch { /* device gone */ }
            output.Dispose();
            output = null;
        }
        reader?.Dispose();
        reader = null;
    }

    private void OnStopped(object? sender, StoppedEventArgs e)
    {
        Stop();
        Finished?.Invoke();
    }

    public void Dispose() => Stop();
}
