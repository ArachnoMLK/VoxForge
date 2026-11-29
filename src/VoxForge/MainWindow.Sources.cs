using System.Collections.ObjectModel;
using System.Security.Cryptography;
using System.Text;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using VoxForge.Audio;

namespace VoxForge;

/// <summary>The Sources page: search websites for sounds and soundboards, preview them and add them to a board.</summary>
public partial class MainWindow
{
    private readonly ObservableCollection<RemoteSoundItem> remoteSounds = new();
    private readonly ObservableCollection<RemoteBoard> remoteBoards = new();
    private readonly PreviewPlayer previewPlayer = new();
    private CancellationTokenSource? sourceLoad;
    private RemoteSoundItem? previewing;
    private bool sourcesReady;
    private bool sourceSelecting;
    private bool addingAll;

    // What is listed now, so "more results" and "back" know where they are.
    private string? sourceQuery;
    private int sourcePage = 1;
    private RemoteBoard? openBoard;
    private ResultsSnapshot? beforeBoard;

    private sealed record ResultsSnapshot(List<RemoteSoundItem> Sounds, List<RemoteBoard> Boards, string Title, string Hint, bool HasMore, double Scroll);

    private static string SourceCache => Path.Combine(AppSettings.DataFolder, "Cache", "Sources");

    private SoundSource CurrentSource => SourceList.SelectedItem as SoundSource ?? SoundSource.All[0];

    private void EnterSources()
    {
        RefreshTargetBoards();
        if (sourcesReady) return;
        sourcesReady = true;
        RemoteSoundList.ItemsSource = remoteSounds;
        RemoteBoardList.ItemsSource = remoteBoards;
        previewPlayer.Finished += () => Dispatcher.BeginInvoke(() =>
        {
            if (previewing is not null) previewing.IsPreviewing = false;
            previewing = null;
        });
        SourceList.ItemsSource = SoundSource.All;
        SourceList.SelectedIndex = 0;
    }

    /// <summary>Only the user's boards can receive sounds; keeps the current choice when it still exists.</summary>
    private void RefreshTargetBoards()
    {
        var previous = TargetBoardCombo.SelectedItem as SoundBoardPage;
        var editable = boards.Where(b => !b.IsBuiltIn).ToList();
        TargetBoardCombo.ItemsSource = editable;
        TargetBoardCombo.SelectedItem = previous is not null && editable.Contains(previous) ? previous
            : CurrentBoard is { IsBuiltIn: false } current ? current
            : editable.FirstOrDefault();
    }

    // ---------- Choosing what to list ----------

    private void OnSourceChanged(object sender, SelectionChangedEventArgs e)
    {
        if (SourceList.SelectedItem is not SoundSource source) return;
        sourceSelecting = true;
        ShelfList.ItemsSource = source.Shelves;
        ShelfList.SelectedItem = null;
        sourceSelecting = false;
        // Keep a typed search when switching site; otherwise show the site's first list.
        if (SourceSearchBox.Text.Trim().Length >= 2) RunSearch();
        else ShelfList.SelectedIndex = 0;
    }

    private void OnShelfChanged(object sender, SelectionChangedEventArgs e)
    {
        if (sourceSelecting || ShelfList.SelectedItem is not SourceShelf shelf) return;
        sourceQuery = null;
        sourceSelecting = true;
        SourceSearchBox.Text = "";
        sourceSelecting = false;
        var source = CurrentSource;
        _ = LoadResultsAsync(cancel => source.BrowseAsync(shelf, 1, cancel), shelf.Name, append: false);
    }

    private void OnSourceSearch(object sender, RoutedEventArgs e) => RunSearch();

    private void OnSourceSearchKey(object sender, KeyEventArgs e)
    {
        if (e.Key != Key.Enter) return;
        e.Handled = true;
        RunSearch();
    }

    private void OnSourceSearchTextChanged(object sender, TextChangedEventArgs e) =>
        SourceSearchPlaceholder.Visibility = SourceSearchBox.Text.Length == 0 ? Visibility.Visible : Visibility.Collapsed;

    private void RunSearch()
    {
        string query = SourceSearchBox.Text.Trim();
        if (query.Length < 2)
        {
            SetStatus("Tape au moins 2 lettres pour chercher", warn: true);
            SourceSearchBox.Focus();
            return;
        }
        sourceQuery = query;
        sourceSelecting = true;
        ShelfList.SelectedItem = null;
        sourceSelecting = false;
        var source = CurrentSource;
        _ = LoadResultsAsync(cancel => source.SearchAsync(query, 1, cancel), $"« {query} » sur {source.Name}", append: false);
    }

    private void OnMoreResults(object sender, RoutedEventArgs e)
    {
        var source = CurrentSource;
        int page = sourcePage + 1;
        if (sourceQuery is { } query)
            _ = LoadResultsAsync(cancel => source.SearchAsync(query, page, cancel), SourceResultTitle.Text, append: true, page);
        else if (ShelfList.SelectedItem is SourceShelf shelf)
            _ = LoadResultsAsync(cancel => source.BrowseAsync(shelf, page, cancel), SourceResultTitle.Text, append: true, page);
    }

    private void OnOpenRemoteBoard(object sender, RoutedEventArgs e)
    {
        if ((sender as FrameworkElement)?.DataContext is not RemoteBoard board) return;
        beforeBoard = new ResultsSnapshot(remoteSounds.ToList(), remoteBoards.ToList(), SourceResultTitle.Text, SourceResultHint.Text,
            MoreResultsButton.Visibility == Visibility.Visible, SourceScroll.VerticalOffset);
        var source = CurrentSource;
        openBoard = board;
        _ = LoadResultsAsync(cancel => source.OpenBoardAsync(board, cancel), board.Name, append: false);
    }

    private void OnSourceBack(object sender, RoutedEventArgs e)
    {
        if (beforeBoard is not { } snapshot) return;
        sourceLoad?.Cancel();
        openBoard = null;
        beforeBoard = null;
        Fill(snapshot.Sounds, snapshot.Boards, append: false);
        SourceResultTitle.Text = snapshot.Title;
        SourceResultHint.Text = snapshot.Hint;
        MoreResultsButton.Visibility = snapshot.HasMore ? Visibility.Visible : Visibility.Collapsed;
        UpdateSourceHeader();
        SourceScroll.UpdateLayout();
        SourceScroll.ScrollToVerticalOffset(snapshot.Scroll);
    }

    // ---------- Loading results ----------

    private async Task LoadResultsAsync(Func<CancellationToken, Task<SourceResults>> fetch, string title, bool append, int page = 1)
    {
        sourceLoad?.Cancel();
        var load = sourceLoad = new CancellationTokenSource();
        if (!append && openBoard is null) beforeBoard = null;
        SourceResultTitle.Text = title;
        SourceResultHint.Text = "Chargement…";
        MoreResultsButton.IsEnabled = false;
        if (!append)
        {
            Fill(Array.Empty<RemoteSoundItem>(), Array.Empty<RemoteBoard>(), append: false);
            SourceEmptyText.Visibility = Visibility.Collapsed;
        }
        UpdateSourceHeader();

        try
        {
            var results = await fetch(load.Token);
            if (load.IsCancellationRequested) return;
            sourcePage = page;
            Fill(results.Sounds.Select(s => new RemoteSoundItem(s)), results.Boards, append);
            MoreResultsButton.Visibility = results.HasMore && results.Sounds.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
            if (!append) SourceScroll.ScrollToTop();

            var parts = new List<string>();
            if (remoteBoards.Count > 0) parts.Add($"{remoteBoards.Count} soundboard{(remoteBoards.Count > 1 ? "s" : "")}");
            string unit = CurrentSource is MusicSource ? "musique" : "son";
            if (remoteSounds.Count > 0) parts.Add($"{remoteSounds.Count} {unit}{(remoteSounds.Count > 1 ? "s" : "")}");
            SourceResultHint.Text = parts.Count == 0 ? "" : string.Join(" · ", parts) +
                (remoteBoards.Count > 0 && remoteSounds.Count == 0 ? " · clique sur une soundboard pour voir ses sons"
                    : CurrentSource is MusicSource ? " · ▶ pour écouter (quelques secondes de téléchargement), + pour l'ajouter et la jouer"
                    : " · ▶ pour écouter, + pour ajouter");
            if (remoteSounds.Count == 0 && remoteBoards.Count == 0)
            {
                SourceEmptyText.Text = sourceQuery is null ? "Rien à afficher ici pour le moment." : $"Aucun résultat pour « {sourceQuery} » sur {CurrentSource.Name}. Essaie un autre mot ou l'autre site.";
                SourceEmptyText.Visibility = Visibility.Visible;
            }
        }
        catch (OperationCanceledException) when (load.IsCancellationRequested)
        {
            // A newer request replaced this one.
        }
        catch (NeedsPageToolException)
        {
            if (load.IsCancellationRequested) return;
            SourceResultHint.Text = "";
            SourceEmptyText.Text = "Les musiques passent par yt-dlp, un outil gratuit qui n'est pas encore installé.";
            SourceEmptyText.Visibility = Visibility.Visible;
            MoreResultsButton.Visibility = Visibility.Collapsed;
            if (DialogShell.Show(this, "Musiques",
                    "Pour chercher et télécharger des musiques, VoxForge utilise yt-dlp, un outil gratuit et open source.\n\n" +
                    "« Installer yt-dlp » l'installe avec winget (une fenêtre de commande s'ouvre : réponds « Y » si elle le demande), " +
                    "puis la recherche reprend toute seule.", "Plus tard", "Installer yt-dlp") == 1 &&
                await InstallPageToolAsync(update: false))
            {
                sourceLoad = null;
                await LoadResultsAsync(fetch, title, append, page);
            }
        }
        catch (Exception ex)
        {
            if (load.IsCancellationRequested) return;
            SourceResultHint.Text = "";
            SourceEmptyText.Text = $"Impossible de joindre {CurrentSource.Name} : {ex.Message}\nVérifie ta connexion puis réessaie.";
            SourceEmptyText.Visibility = Visibility.Visible;
            MoreResultsButton.Visibility = Visibility.Collapsed;
        }
        finally
        {
            MoreResultsButton.IsEnabled = true;
            UpdateSourceHeader();
        }
    }

    private void Fill(IEnumerable<RemoteSoundItem> sounds, IEnumerable<RemoteBoard> found, bool append)
    {
        if (!append)
        {
            StopPreview();
            remoteSounds.Clear();
            remoteBoards.Clear();
        }
        var known = remoteSounds.Select(s => s.Sound.AudioUrl).ToHashSet();
        foreach (var sound in sounds)
            if (known.Add(sound.Sound.AudioUrl)) remoteSounds.Add(sound);
        foreach (var board in found) remoteBoards.Add(board);
        if (!append && (remoteSounds.Count > 0 || remoteBoards.Count > 0)) WindowLook.Reveal(SourceScroll);
    }

    private void UpdateSourceHeader()
    {
        SourceBackButton.Visibility = beforeBoard is not null ? Visibility.Visible : Visibility.Collapsed;
        bool any = remoteSounds.Any(s => s.CanAdd);
        AddAllButton.Visibility = remoteSounds.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
        AddAllButton.IsEnabled = any && !addingAll;
        if (!addingAll)
            AddAllText.Text = openBoard is not null ? "Importer toute la soundboard" : "Tout ajouter";
    }

    // ---------- Preview ----------

    private async void OnPreviewRemoteSound(object sender, RoutedEventArgs e)
    {
        if ((sender as FrameworkElement)?.DataContext is not RemoteSoundItem item) return;
        if (item.IsPreviewing)
        {
            StopPreview();
            return;
        }
        StopPreview();
        previewing = item;
        item.IsPreviewing = true;
        try
        {
            string file = await CachedFileAsync(item.Sound, CancellationToken.None);
            if (previewing != item) return; // another preview started meanwhile
            previewPlayer.Play(file, (float)SoundVolume.Value);
        }
        catch (Exception ex)
        {
            item.IsPreviewing = false;
            if (previewing == item) previewing = null;
            SetStatus($"Écoute impossible : {ex.Message}", warn: true);
        }
    }

    private void StopPreview()
    {
        previewPlayer.Stop();
        if (previewing is not null) previewing.IsPreviewing = false;
        previewing = null;
    }

    // Downloads in progress, so a preview and an add of the same sound share one download.
    private static readonly Dictionary<string, Task<string>> cacheDownloads = new();

    /// <summary>Downloads a sound once into the cache (shared by preview and add). Called on the UI thread.</summary>
    private static Task<string> CachedFileAsync(RemoteSound sound, CancellationToken cancel)
    {
        if (cacheDownloads.TryGetValue(sound.AudioUrl, out var running)) return running;
        var task = DownloadToCacheAsync(sound, cancel);
        cacheDownloads[sound.AudioUrl] = task;
        _ = task.ContinueWith(_ => cacheDownloads.Remove(sound.AudioUrl), TaskScheduler.FromCurrentSynchronizationContext());
        return task;
    }

    private static async Task<string> DownloadToCacheAsync(RemoteSound sound, CancellationToken cancel)
    {
        string key = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(sound.AudioUrl)))[..20];
        string folder = Path.Combine(SourceCache, key);
        // Only a finished sound file counts (yt-dlp writes ".part" files while downloading).
        if (Directory.Exists(folder) && Directory.GetFiles(folder).FirstOrDefault(SoundBoardLibrary.IsSoundFile) is { } cached) return cached;
        if (Directory.Exists(folder)) Directory.Delete(folder, recursive: true);
        try
        {
            // Videos go through yt-dlp, which keeps only the audio track.
            return sound.ViaPageTool
                ? await LinkImporter.DownloadAsync(sound.AudioUrl, folder, null, cancel)
                : await SourceDownloads.DownloadAsync(sound, folder, cancel);
        }
        catch
        {
            try { Directory.Delete(folder, recursive: true); } catch { /* nothing cached */ }
            throw;
        }
    }

    // ---------- Adding to a board ----------

    private async void OnAddRemoteSound(object sender, RoutedEventArgs e)
    {
        if ((sender as FrameworkElement)?.DataContext is not RemoteSoundItem item || !item.CanAdd) return;
        if (TargetBoardCombo.SelectedItem is not SoundBoardPage board)
        {
            SetStatus("Crée d'abord une soundboard dans l'onglet Soundboards", warn: true);
            return;
        }
        if (await AddRemoteAsync(item, board) is { } error)
            SetStatus($"« {item.Name} » non ajouté : {error}", warn: true);
        else
            SetStatus($"« {item.Name} » ajouté à « {board.Name} »", ok: true);
        UpdateSourceHeader();
    }

    private async void OnAddAllSounds(object sender, RoutedEventArgs e)
    {
        if (addingAll) return;
        var items = remoteSounds.Where(s => s.CanAdd).ToList();
        if (items.Count == 0) return;

        SoundBoardPage? board;
        if (openBoard is not null)
        {
            // A whole board from a site becomes a board of its own, named like it.
            string name = SourceDownloads.FileName(openBoard.Name);
            board = boards.FirstOrDefault(b => !b.IsBuiltIn && string.Equals(b.Name, name, StringComparison.OrdinalIgnoreCase));
            if (board is null)
            {
                try
                {
                    board = SoundBoardLibrary.Create(name);
                    boards.Add(board);
                    RefreshTargetBoards();
                }
                catch (Exception ex)
                {
                    SetStatus($"Impossible de créer la soundboard : {ex.Message}", warn: true);
                    return;
                }
            }
        }
        else
        {
            board = TargetBoardCombo.SelectedItem as SoundBoardPage;
            if (board is null)
            {
                SetStatus("Crée d'abord une soundboard dans l'onglet Soundboards", warn: true);
                return;
            }
            if (items.Count > 15 && DialogShell.Show(this, "Tout ajouter",
                    $"Ajouter les {items.Count} sons de la liste à « {board.Name} » ?", "Annuler", "Ajouter") != 1)
                return;
        }

        addingAll = true;
        AddAllButton.IsEnabled = false;
        int done = 0, failed = 0;
        using var gate = new SemaphoreSlim(4);
        var tasks = items.Select(async item =>
        {
            await gate.WaitAsync();
            try
            {
                if (await AddRemoteAsync(item, board) is not null) failed++;
            }
            finally
            {
                gate.Release();
                done++;
                AddAllText.Text = $"Ajout… {done}/{items.Count}";
            }
        }).ToList();
        await Task.WhenAll(tasks);
        addingAll = false;
        UpdateSourceHeader();

        int added = items.Count - failed;
        SetStatus(failed == 0
                ? $"{added} son{(added > 1 ? "s" : "")} ajouté{(added > 1 ? "s" : "")} à « {board.Name} » (onglet Soundboards)"
                : $"{added} ajouté(s) à « {board.Name} », {failed} illisible(s)",
            ok: failed == 0, warn: failed > 0);
    }

    /// <summary>Downloads and imports one sound. Returns null on success, else the reason.</summary>
    private async Task<string?> AddRemoteAsync(RemoteSoundItem item, SoundBoardPage board)
    {
        string fileName = SourceDownloads.FileName(item.Name);
        if (board.Clips.Any(c => string.Equals(c.Name, fileName, StringComparison.OrdinalIgnoreCase)))
        {
            item.State = "added"; // already in that board
            return null;
        }
        item.State = "loading";
        string temp = Path.Combine(Path.GetTempPath(), "VoxForge", "Sources", Guid.NewGuid().ToString("N"));
        try
        {
            string cached = await CachedFileAsync(item.Sound, CancellationToken.None);
            Directory.CreateDirectory(temp);
            string named = Path.Combine(temp, fileName + Path.GetExtension(cached));
            File.Copy(cached, named);
            int rate = engine.SampleRate;
            var clip = await Task.Run(() => SoundBoardLibrary.ImportFile(board, named, rate));
            board.Clips.Add(clip);
            ApplyHotkeys();
            item.State = "added";
            return null;
        }
        catch (Exception ex)
        {
            item.State = "failed";
            return ex.Message;
        }
        finally
        {
            try { Directory.Delete(temp, recursive: true); } catch { /* temp folder */ }
        }
    }
}
