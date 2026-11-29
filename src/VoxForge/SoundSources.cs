using System.Net;
using System.Net.Http;
using System.Text.Json;
using System.Text.RegularExpressions;

namespace VoxForge;

/// <summary>
/// One sound found on a website: a name and a link to its audio. <paramref name="ViaPageTool"/> marks a page
/// (a video) whose audio yt-dlp extracts, instead of a direct audio file.
/// </summary>
public sealed record RemoteSound(string Name, string AudioUrl, string? PageUrl, TimeSpan? Duration, string? Details = null, bool ViaPageTool = false)
{
    public string DurationText => Duration is { } d ? (d.TotalMinutes >= 1 ? $"{(int)d.TotalMinutes}:{d.Seconds:00}" : $"{Math.Max(1, (int)Math.Round(d.TotalSeconds))} s") : "";
}

/// <summary>A whole soundboard published on a website; opening it lists its sounds.</summary>
public sealed record RemoteBoard(string Name, string PageUrl, string? Details);

/// <summary>A list a source can show without a search (trending, a category, popular boards…).</summary>
public sealed record SourceShelf(string Key, string Name);

/// <summary>What a page of results holds: sounds, boards, or both, and whether a next page exists.</summary>
public sealed record SourceResults(IReadOnlyList<RemoteSound> Sounds, IReadOnlyList<RemoteBoard> Boards, bool HasMore);

/// <summary>A website VoxForge can search and download sounds from.</summary>
public abstract class SoundSource
{
    protected static readonly HttpClient Http = CreateClient();

    public abstract string Id { get; }
    public abstract string Name { get; }
    public abstract string Description { get; }
    public abstract string HomeUrl { get; }
    public abstract IReadOnlyList<SourceShelf> Shelves { get; }

    public abstract Task<SourceResults> BrowseAsync(SourceShelf shelf, int page, CancellationToken cancel);
    public abstract Task<SourceResults> SearchAsync(string query, int page, CancellationToken cancel);

    /// <summary>Lists the sounds of a board from this source.</summary>
    public virtual Task<SourceResults> OpenBoardAsync(RemoteBoard board, CancellationToken cancel) =>
        Task.FromResult(new SourceResults(Array.Empty<RemoteSound>(), Array.Empty<RemoteBoard>(), false));

    public override string ToString() => Name;

    public static IReadOnlyList<SoundSource> All { get; } = new SoundSource[] { new MyInstantsSource(), new SoundboardsSource(), new MusicSource() };

    protected static async Task<string> GetPageAsync(string url, CancellationToken cancel)
    {
        using var response = await Http.GetAsync(url, cancel);
        if (response.StatusCode == HttpStatusCode.NotFound) return "";
        if (!response.IsSuccessStatusCode)
            throw new InvalidDataException($"le site a répondu « {(int)response.StatusCode} {response.ReasonPhrase} »");
        return await response.Content.ReadAsStringAsync(cancel);
    }

    protected static string Clean(string text) =>
        Regex.Replace(WebUtility.HtmlDecode(text), @"\s+", " ").Trim();

    private static HttpClient CreateClient()
    {
        var handler = new HttpClientHandler { AutomaticDecompression = DecompressionMethods.All };
        var client = new HttpClient(handler) { Timeout = TimeSpan.FromSeconds(30) };
        // Some sites answer plain clients with a block page; present a regular browser.
        client.DefaultRequestHeaders.UserAgent.ParseAdd("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0 Safari/537.36 VoxForge");
        client.DefaultRequestHeaders.AcceptLanguage.ParseAdd("fr-FR,fr;q=0.9,en;q=0.8");
        return client;
    }
}

/// <summary>myinstants.com: short meme sounds ("instants"), trending lists, categories and search.</summary>
public sealed class MyInstantsSource : SoundSource
{
    private const string Site = "https://www.myinstants.com";

    private static readonly Regex Instant = new(
        @"onclick=""play\('(?<mp3>/media/sounds/[^']+)'[^""]*""[\s\S]{0,600}?<a href=""(?<page>/[^""]+)""[^>]*class=""instant-link[^""]*"">(?<name>[^<]*)</a>",
        RegexOptions.Compiled);

    public override string Id => "myinstants";
    public override string Name => "MyInstants";
    public override string Description => "Des milliers de petits sons de mèmes, triés par tendance et catégorie.";
    public override string HomeUrl => Site + "/fr/index/fr/";

    public override IReadOnlyList<SourceShelf> Shelves { get; } = new[]
    {
        new SourceShelf("/fr/index/fr/", "Tendances France"),
        new SourceShelf("/fr/index/us/", "Tendances monde"),
        new SourceShelf("/fr/categories/memes/", "Mèmes"),
        new SourceShelf("/fr/categories/reactions/", "Réactions"),
        new SourceShelf("/fr/categories/tiktok%20trends/", "TikTok"),
        new SourceShelf("/fr/categories/games/", "Jeux vidéo"),
        new SourceShelf("/fr/categories/anime%20&%20manga/", "Animés"),
        new SourceShelf("/fr/categories/movies/", "Films"),
        new SourceShelf("/fr/categories/television/", "Télé"),
        new SourceShelf("/fr/categories/music/", "Musique"),
        new SourceShelf("/fr/categories/sound%20effects/", "Bruitages"),
        new SourceShelf("/fr/categories/pranks/", "Blagues"),
        new SourceShelf("/fr/categories/sports/", "Sport"),
        new SourceShelf("/fr/categories/viral/", "Viral"),
    };

    public override Task<SourceResults> BrowseAsync(SourceShelf shelf, int page, CancellationToken cancel) =>
        LoadAsync(Site + shelf.Key + (page > 1 ? $"?page={page}" : ""), cancel);

    public override Task<SourceResults> SearchAsync(string query, int page, CancellationToken cancel) =>
        LoadAsync($"{Site}/fr/search/?name={Uri.EscapeDataString(query)}" + (page > 1 ? $"&page={page}" : ""), cancel);

    /// <summary>Parses a myinstants result page (internal for tests).</summary>
    internal static List<RemoteSound> Parse(string html)
    {
        var sounds = new List<RemoteSound>();
        var seen = new HashSet<string>();
        foreach (Match m in Instant.Matches(html))
        {
            string mp3 = Site + m.Groups["mp3"].Value;
            if (!seen.Add(mp3)) continue;
            string name = Clean(m.Groups["name"].Value);
            sounds.Add(new RemoteSound(name.Length > 0 ? name : "Son", mp3, Site + m.Groups["page"].Value, null));
        }
        return sounds;
    }

    private static async Task<SourceResults> LoadAsync(string url, CancellationToken cancel)
    {
        var sounds = Parse(await GetPageAsync(url, cancel));
        // A full page holds a few dozen instants; a short one is the last.
        return new SourceResults(sounds, Array.Empty<RemoteBoard>(), sounds.Count >= 20);
    }
}

/// <summary>101soundboards.com: whole soundboards (games, shows, memes) and sound search.</summary>
public sealed class SoundboardsSource : SoundSource
{
    private const string Site = "https://www.101soundboards.com";

    private static readonly Regex LdJson = new(@"<script type=""application/ld\+json"">([\s\S]*?)</script>", RegexOptions.Compiled);
    private static readonly Regex BoardLink = new(
        @"<a[^>]+href=""(?:https://www\.101soundboards\.com)?(?<path>/boards/\d+-[^""#?]*)""[^>]*>(?<body>[\s\S]*?)</a>", RegexOptions.Compiled);

    public override string Id => "101soundboards";
    public override string Name => "101soundboards";
    public override string Description => "Des soundboards complètes de jeux, séries et personnages, à importer d'un coup.";
    public override string HomeUrl => Site + "/";

    public override IReadOnlyList<SourceShelf> Shelves { get; } = new[]
    {
        new SourceShelf("/", "Soundboards populaires"),
    };

    public override async Task<SourceResults> BrowseAsync(SourceShelf shelf, int page, CancellationToken cancel)
    {
        if (page > 1) return new SourceResults(Array.Empty<RemoteSound>(), Array.Empty<RemoteBoard>(), false);
        return new SourceResults(Array.Empty<RemoteSound>(), ParseBoards(await GetPageAsync(Site + shelf.Key, cancel)), false);
    }

    public override async Task<SourceResults> SearchAsync(string query, int page, CancellationToken cancel)
    {
        if (page > 1) return new SourceResults(Array.Empty<RemoteSound>(), Array.Empty<RemoteBoard>(), false);
        string html = await GetPageAsync($"{Site}/search/{Uri.EscapeDataString(query)}", cancel);
        return new SourceResults(ParseSounds(html, null), ParseBoards(html), false);
    }

    public override async Task<SourceResults> OpenBoardAsync(RemoteBoard board, CancellationToken cancel)
    {
        string html = await GetPageAsync(board.PageUrl, cancel);
        return new SourceResults(ParseSounds(html, board.Name), Array.Empty<RemoteBoard>(), false);
    }

    /// <summary>Reads the schema.org AudioObject entries of a page (internal for tests).</summary>
    internal static List<RemoteSound> ParseSounds(string html, string? boardName)
    {
        var sounds = new List<RemoteSound>();
        var seen = new HashSet<string>();
        foreach (Match m in LdJson.Matches(html))
        {
            JsonDocument doc;
            try { doc = JsonDocument.Parse(m.Groups[1].Value); }
            catch (JsonException) { continue; }
            using (doc) Collect(doc.RootElement, sounds, seen, boardName);
        }
        return sounds;
    }

    /// <summary>Board links on a page, without duplicates (internal for tests).</summary>
    internal static List<RemoteBoard> ParseBoards(string html)
    {
        var boards = new List<RemoteBoard>();
        var seen = new HashSet<string>();
        foreach (Match m in BoardLink.Matches(html))
        {
            string path = m.Groups["path"].Value;
            if (path.StartsWith("/boards/create", StringComparison.Ordinal) || !seen.Add(path)) continue;
            string text = Clean(Regex.Replace(m.Groups["body"].Value, "<[^>]+>", " "));
            // Link text is "Name 1,077 15,423": the trailing numbers are counters.
            var counters = Regex.Match(text, @"^(?<name>.*?)\s+(?<a>[\d,.]+)\s+(?<b>[\d,.]+)$");
            string name = counters.Success ? counters.Groups["name"].Value : text;
            if (name.Length == 0) name = Clean(path[(path.IndexOf('-') + 1)..].Replace('-', ' '));
            boards.Add(new RemoteBoard(name, Site + path, null));
        }
        return boards;
    }

    private static void Collect(JsonElement e, List<RemoteSound> sounds, HashSet<string> seen, string? boardName)
    {
        if (e.ValueKind == JsonValueKind.Array)
        {
            foreach (var item in e.EnumerateArray()) Collect(item, sounds, seen, boardName);
            return;
        }
        if (e.ValueKind != JsonValueKind.Object) return;
        if (e.TryGetProperty("@type", out var type) && type.ValueKind == JsonValueKind.String && type.GetString() == "AudioObject" &&
            e.TryGetProperty("contentUrl", out var content) && content.GetString() is { Length: > 0 } url && seen.Add(url))
        {
            string name = e.TryGetProperty("name", out var n) ? n.GetString() ?? "" : "";
            sounds.Add(new RemoteSound(TidyName(name, boardName), url,
                e.TryGetProperty("url", out var page) ? page.GetString() : null,
                e.TryGetProperty("duration", out var d) ? ParseDuration(d.GetString()) : null));
            return;
        }
        foreach (var property in e.EnumerateObject()) Collect(property.Value, sounds, seen, boardName);
    }

    /// <summary>"♪ Flap - Flappy Bird Sounds" becomes "Flap" when read from that board's page.</summary>
    private static string TidyName(string name, string? boardName)
    {
        // The site prefixes names with symbols such as ♪, ♯ or an emoji: keep from the first letter or digit.
        name = Clean(name);
        int start = 0;
        while (start < name.Length && !char.IsLetterOrDigit(name, start)) start++;
        name = name[start..];
        // On a board page every name ends with " - <board title>", which may differ from the link text.
        int cut = boardName is null ? -1 : name.LastIndexOf(" - ", StringComparison.Ordinal);
        if (cut > 0) name = name[..cut];
        return name.Length > 0 ? name : "Son";
    }

    private static TimeSpan? ParseDuration(string? iso)
    {
        if (string.IsNullOrEmpty(iso)) return null;
        try { return System.Xml.XmlConvert.ToTimeSpan(iso); }
        catch (FormatException) { return null; }
    }
}

/// <summary>
/// Music from YouTube, found and downloaded through yt-dlp (installed by the user, see <see cref="LinkImporter"/>).
/// Only tracks up to the pad limit of 10 minutes are listed.
/// </summary>
public sealed class MusicSource : SoundSource
{
    private const int PageSize = 20;

    public override string Id => "music";
    public override string Name => "Musiques";
    public override string Description => "Cherche n'importe quelle musique (via YouTube et yt-dlp) et joue-la dans ta voix.";
    public override string HomeUrl => "https://www.youtube.com/";

    // Ready-made searches shown as chips.
    public override IReadOnlyList<SourceShelf> Shelves { get; } = new[]
    {
        // Queries aim at single tracks: mixes and compilations are longer than a pad can hold.
        new SourceShelf("hit 2026 clip officiel", "Hits du moment"),
        new SourceShelf("rap fr 2026 clip officiel", "Rap FR"),
        new SourceShelf("son viral tiktok 2026 audio", "Viral TikTok"),
        new SourceShelf("video game theme song original soundtrack", "Musiques de jeux"),
        new SourceShelf("anime opening full song", "Openings d'animés"),
        new SourceShelf("chill lofi type beat", "Lo-fi"),
        new SourceShelf("epic orchestral music track", "Épique"),
        new SourceShelf("meme song original", "Musiques de mèmes"),
    };

    public override Task<SourceResults> BrowseAsync(SourceShelf shelf, int page, CancellationToken cancel) => SearchAsync(shelf.Key, page, cancel);

    public override async Task<SourceResults> SearchAsync(string query, int page, CancellationToken cancel)
    {
        string tool = LinkImporter.FindPageTool() ?? throw new NeedsPageToolException();
        // yt-dlp search has no offset: ask for every page up to this one and keep the last.
        int wanted = PageSize * page;
        string json = await LinkImporter.RunToolForTextAsync(tool, new[]
        {
            "--flat-playlist", "--dump-single-json", "--no-warnings", "--", $"ytsearch{wanted}:{query}",
        }, cancel);
        var all = Parse(json);
        var pageItems = all.Skip(PageSize * (page - 1)).Where(s => s.Duration is null || s.Duration <= TimeSpan.FromSeconds(Audio.SoundClip.MaxSeconds)).ToList();
        return new SourceResults(pageItems, Array.Empty<RemoteBoard>(), all.Count >= wanted && page < 5);
    }

    /// <summary>Reads yt-dlp's flat search JSON (internal for tests).</summary>
    internal static List<RemoteSound> Parse(string json)
    {
        var sounds = new List<RemoteSound>();
        using var doc = JsonDocument.Parse(json);
        if (!doc.RootElement.TryGetProperty("entries", out var entries) || entries.ValueKind != JsonValueKind.Array) return sounds;
        foreach (var e in entries.EnumerateArray())
        {
            string? url = e.TryGetProperty("url", out var u) ? u.GetString() : null;
            string? id = e.TryGetProperty("id", out var i) ? i.GetString() : null;
            if (string.IsNullOrEmpty(url) && !string.IsNullOrEmpty(id)) url = "https://www.youtube.com/watch?v=" + id;
            if (string.IsNullOrEmpty(url) || !url.Contains("watch?v=", StringComparison.Ordinal)) continue; // skip channels and playlists
            string title = e.TryGetProperty("title", out var t) ? Clean(t.GetString() ?? "") : "";
            string? channel = e.TryGetProperty("channel", out var c) ? c.GetString() : e.TryGetProperty("uploader", out var up) ? up.GetString() : null;
            TimeSpan? duration = e.TryGetProperty("duration", out var d) && d.ValueKind == JsonValueKind.Number ? TimeSpan.FromSeconds(d.GetDouble()) : null;
            sounds.Add(new RemoteSound(title.Length > 0 ? title : "Musique", url, url, duration, channel, ViaPageTool: true));
        }
        return sounds;
    }
}

/// <summary>A sound in the Sources result list, with its preview and download state.</summary>
public sealed class RemoteSoundItem : VoxForge.Audio.Observable
{
    private bool previewing;
    private string state = "";

    public RemoteSoundItem(RemoteSound sound) => Sound = sound;

    public RemoteSound Sound { get; }
    public string Name => Sound.Name;
    public string DurationText => Sound.DurationText;
    public string? Details => Sound.Details;
    public bool HasDetails => !string.IsNullOrEmpty(Sound.Details);

    public bool IsPreviewing
    {
        get => previewing;
        set
        {
            if (previewing == value) return;
            previewing = value;
            Notify();
            Notify(nameof(PreviewIcon));
        }
    }

    /// <summary>Segoe Fluent glyph: play, or stop while the preview plays.</summary>
    public string PreviewIcon => previewing ? "" : "";

    /// <summary>"", "loading", "added" or "failed".</summary>
    public string State
    {
        get => state;
        set
        {
            if (state == value) return;
            state = value;
            Notify();
            Notify(nameof(AddIcon));
            Notify(nameof(CanAdd));
        }
    }

    public string AddIcon => state switch { "added" => "", "loading" => "", "failed" => "", _ => "" };
    public bool CanAdd => state is "" or "failed";
}

/// <summary>Downloads sounds found by a <see cref="SoundSource"/>.</summary>
public static class SourceDownloads
{
    private const long MaxBytes = 60L * 1024 * 1024;
    private static readonly HttpClient Http = CreateClient();

    /// <summary>Saves the sound into <paramref name="folder"/> under its own name and returns the file path.</summary>
    public static async Task<string> DownloadAsync(RemoteSound sound, string folder, CancellationToken cancel)
    {
        Directory.CreateDirectory(folder);
        using var response = await Http.GetAsync(sound.AudioUrl, HttpCompletionOption.ResponseHeadersRead, cancel);
        if (!response.IsSuccessStatusCode)
            throw new InvalidDataException($"le site a répondu « {(int)response.StatusCode} {response.ReasonPhrase} »");
        if (response.Content.Headers.ContentLength > MaxBytes) throw new InvalidDataException("fichier trop gros");
        string? type = response.Content.Headers.ContentType?.MediaType;
        if (type is not null && type.Contains("html", StringComparison.OrdinalIgnoreCase))
            throw new InvalidDataException("le site n'a pas renvoyé de son");

        string extension = Path.GetExtension(new Uri(sound.AudioUrl).AbsolutePath).ToLowerInvariant();
        if (!SoundBoardLibrary.IsSoundFile("x" + extension)) extension = ".mp3";
        string path = Path.Combine(folder, FileName(sound.Name) + extension);
        await using (var source = await response.Content.ReadAsStreamAsync(cancel))
        await using (var target = File.Create(path))
        {
            var buffer = new byte[81920];
            long total = 0;
            int read;
            while ((read = await source.ReadAsync(buffer, cancel)) > 0)
            {
                total += read;
                if (total > MaxBytes) throw new InvalidDataException("fichier trop gros");
                await target.WriteAsync(buffer.AsMemory(0, read), cancel);
            }
        }
        return path;
    }

    public static string FileName(string name)
    {
        var invalid = Path.GetInvalidFileNameChars();
        string cleaned = new string(name.Where(c => !invalid.Contains(c)).ToArray()).Trim('.', ' ');
        if (cleaned.Length > 60) cleaned = cleaned[..60].Trim();
        return cleaned.Length > 0 ? cleaned : "Son";
    }

    private static HttpClient CreateClient()
    {
        var client = new HttpClient { Timeout = TimeSpan.FromMinutes(3) };
        client.DefaultRequestHeaders.UserAgent.ParseAdd("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0 Safari/537.36 VoxForge");
        return client;
    }
}
