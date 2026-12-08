// Synthetic assemblies used to exercise metadata parsing without loading plugins.
#if BEPINEX_STUB
namespace BepInEx
{
    [System.AttributeUsage(System.AttributeTargets.Class)]
    public sealed class BepInPlugin : System.Attribute
    {
        public BepInPlugin(string guid, string name, string version) {}
    }
}
namespace BepInEx.Configuration
{
    public sealed class ConfigFile
    {
        public T Bind<T>(string section, string key, T value) { return value; }
    }
}
#else
namespace Fixtures
{
#if CONFIG_USER
    [BepInEx.BepInPlugin("fixture.runtime", "Runtime", "1.0.0")]
    public sealed class Runtime
    {
        public void Configure(BepInEx.Configuration.ConfigFile config) { config.Bind("General", "Enabled", true); }
    }
#else
    [BepInEx.BepInPlugin("fixture.first", "First", "1.0.0")]
    public sealed class First {}

    [BepInEx.BepInPlugin("fixture.second", "Second", "1.0.0")]
    public sealed class Second {}

    public sealed class Library
    {
        public const string NotAPlugin = "fixture.unclaimed";
    }
#endif
}
#endif
