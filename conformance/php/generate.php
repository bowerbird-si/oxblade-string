<?php

declare(strict_types=1);

use Carbon\CarbonImmutable;
use Composer\InstalledVersions;
use Flynsarmy\DbBladeCompiler\DbBladeCompiler;
use Flynsarmy\DbBladeCompiler\DbBladeCompilerServiceProvider;
use Flynsarmy\DbBladeCompiler\DbView as DbViewInstance;
use Flynsarmy\DbBladeCompiler\Facades\DbView;
use Illuminate\Auth\GenericUser;
use Illuminate\Contracts\Console\Kernel;
use Illuminate\Database\Eloquent\Model;
use Illuminate\Filesystem\Filesystem;
use Illuminate\Foundation\Application;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Gate;
use Illuminate\Support\MessageBag;
use Illuminate\Support\ViewErrorBag;
use Symfony\Component\VarDumper\Cloner\VarCloner;
use Symfony\Component\VarDumper\Dumper\CliDumper;
use Symfony\Component\VarDumper\VarDumper;
use Wpb\String_Blade_Compiler\Facades\StringBlade;
use Wpb\String_Blade_Compiler\StringBladeServiceProvider;

require __DIR__.'/vendor/autoload.php';

chdir(__DIR__);

const GROUPS = ['blade', 'string', 'db'];
const JSON_FORMAT = JSON_THROW_ON_ERROR | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE;

final class OracleFailure extends LogicException {}

final class OracleModel extends Model
{
    protected $guarded = [];

}

function jsonText(mixed $value, int $flags = 0): string
{
    return json_encode($value, JSON_FORMAT | $flags);
}

function writeFile(string $path, string $contents): void
{
    if (file_put_contents($path, $contents) === false) {
        throw new RuntimeException("Cannot write $path");
    }
}

function makeDirectory(string $path): void
{
    if (!is_dir($path) && !mkdir($path, 0700, true)) {
        throw new RuntimeException("Cannot create $path");
    }
}

/** A child uses one Laravel application and no state from any other case. */
function boot(string $tmp, array $setup, bool $database): Application
{
    date_default_timezone_set('UTC');
    setlocale(LC_ALL, 'C');
    ini_set('precision', '14');
    ini_set('serialize_precision', '-1');
    ini_set('display_errors', 'stderr');
    error_reporting(E_ALL);

    foreach (['STRING_BLADE_CACHE_TIMEOUT', 'STRING_BLADE_AUTOLOAD'] as $name) {
        unset($_ENV[$name], $_SERVER[$name]);
        putenv($name);
    }
    foreach ($setup['env'] ?? [] as $name => $value) {
        $_ENV[$name] = $value;
    }

    makeDirectory("$tmp/bootstrap/cache");
    makeDirectory("$tmp/compiled");
    makeDirectory("$tmp/views");
    $app = Application::configure(basePath: __DIR__)->create();
    $app->useBootstrapPath("$tmp/bootstrap");
    $app->make(Kernel::class)->bootstrap();
    $app->instance('env', 'production');
    config([
        'app.env' => 'production',
        'app.debug' => false,
        'app.timezone' => 'UTC',
        'app.locale' => 'en',
        'view.paths' => ["$tmp/views"],
        'view.compiled' => "$tmp/compiled",
        'session.driver' => 'array',
        'logging.default' => 'null',
        'logging.deprecations.channel' => 'null',
    ]);
    $app->setLocale('en');
    Carbon::setTestNow('2026-12-04 10:00:00 UTC');
    CarbonImmutable::setTestNow(Carbon::getTestNow());

    if ($database && !$app->getProvider(DbBladeCompilerServiceProvider::class)) {
        $app->register(DbBladeCompilerServiceProvider::class);
    }
    return $app;
}

function registerStringEngine(Application $app, string $tmp, array $setup): StringBladeServiceProvider
{
    foreach (['autoload_custom_directives', 'default_ttl'] as $name) {
        if (array_key_exists($name, $setup)) {
            config(['blade.'.($name === 'default_ttl' ? 'secondsTemplateCacheExpires' : $name) => $setup[$name]]);
        }
    }
    // A finder case intentionally gives the provider an already-resolved finder to rebuild.
    if (isset($setup['preserve_namespace'])) {
        app('view')->addNamespace($setup['preserve_namespace'], "$tmp/views/".$setup['preserve_namespace']);
    }
    $provider = $app->register(StringBladeServiceProvider::class);
    if ($setup['refresh_factory'] ?? false) {
        $app->forgetInstance('view');
    }
    app('view')->getEngineFromStringKey('stringblade');
    return $provider;
}

function setupViews(array $case, string $tmp): void
{
    $factory = app('view');
    $setup = $case['setup'] ?? [];
    foreach ($case['views'] ?? [] as $name => $template) {
        $parts = explode('::', $name, 2);
        $relative = str_replace('.', '/', end($parts)).'.blade.php';
        $directory = "$tmp/views";
        if (count($parts) === 2) {
            $directory .= '/'.$parts[0];
            if (($setup['preserve_namespace'] ?? null) !== $parts[0]) {
                $factory->addNamespace($parts[0], $directory);
            }
        }
        makeDirectory(dirname("$directory/$relative"));
        writeFile("$directory/$relative", $template);
    }
    foreach ($setup['shared'] ?? [] as $key => $value) {
        $factory->share($key, $value);
    }
    if (isset($setup['session_token'])) {
        $request = app('request');
        $session = app('session')->driver();
        $session->put('_token', $setup['session_token']);
        $request->setLaravelSession($session);
    }
    if (isset($setup['user'])) {
        auth()->guard()->setUser(new GenericUser($setup['user']));
    }
    foreach ($setup['abilities'] ?? [] as $ability => $allowed) {
        Gate::define($ability, static fn (?GenericUser $user): bool => $allowed);
    }
    if (isset($setup['errors'])) {
        $factory->share('errors', (new ViewErrorBag)->put('default', new MessageBag($setup['errors'])));
    }
    foreach ($setup['translations'] ?? [] as $key => $translation) {
        app('translator')->addLines([$key => $translation], 'en');
    }
}

function arrayAccess(object $view): string
{
    $view['test'] = 'set';
    $stored = isset($view['test']) ? $view['test'] : 'missing';
    unset($view['test']);
    return $stored.'/'.(isset($view['test']) ? 'present' : 'removed');
}

function ageFile(string $path, int $age, int $now): void
{
    if (!is_file($path) || !touch($path, $now - $age)) {
        throw new RuntimeException("Cannot set the compiled file's age: $path");
    }
    clearstatcache(true, $path);
}

function stringCase(array $case, StringBladeServiceProvider $provider, array &$facts): string
{
    $setup = $case['setup'] ?? [];
    $operation = $setup['operation'] ?? 'render';
    $compiler = app('stringblade.compiler');
    $factory = app('view');
    $engine = $factory->getEngineFromStringKey('stringblade');
    $directive = static fn ($value) => "<?php echo strtoupper($value); ?>";
    if (($setup['directive'] ?? null) === 'file') {
        app('blade.compiler')->directive('oracleUpper', $directive);
    } elseif (($setup['directive'] ?? null) === 'string') {
        $compiler->directive('oracleUpper', $directive);
    }
    if ($setup['condition'] ?? false) {
        $condition = static fn ($hour): bool => $hour >= 9;
        $compiler->if('oracleOpen', $condition);
        if ($setup['condition'] === 'both') {
            app('blade.compiler')->if('oracleOpen', $condition);
        }
        // Laravel compiles the condition call through app('blade.compiler'), not this instance.
    }
    if ($setup['component'] ?? false) {
        $compiler->component('oracle.card', 'oracle-card');
    }
    if ($setup['extend'] ?? false) {
        $compiler->extend(static fn ($value) => str_replace('ORACLE_ORIGINAL', 'ORACLE_EXTENDED', $value));
    }
    if (isset($setup['custom_tags'])) {
        foreach ($setup['custom_tags'] as $method => [$open, $close]) {
            $compiler->$method($open, $close);
        }
    }
    if (isset($setup['echo_format'])) {
        $compiler->setEchoFormat($setup['echo_format']);
    }
    if ($setup['dump'] ?? false) {
        // Use the real @dump and @dd calls, without terminal detection, colors or source paths.
        $cloner = new VarCloner;
        $dumper = new CliDumper('php://output');
        $dumper->setColors(false);
        VarDumper::setHandler(static fn ($value) => $dumper->dump($cloner->cloneVar($value)));
    }

    $now = time();  // SBC uses native time(), not Carbon.
    $data = $case['data'];
    if (isset($setup['renderable_view'])) {
        $data['fragment'] = $factory->make($setup['renderable_view'], $data);
    }
    $input = array_intersect_key($setup, array_flip(['cache_key', 'secondsTemplateCacheExpires', 'templateRefKey']));
    if (!($setup['omit_template'] ?? false)) {
        $input['template'] = $case['php'];
    }
    $pattern = $setup['match_name'] ?? md5($case['php'] ?? '');
    foreach (['creator', 'composer'] as $hook) {
        if (isset($setup[$hook])) {
            $factory->$hook($pattern, static fn ($view) => $view->with($setup[$hook]));
        }
    }

    if ($operation === 'facade') {
        StringBlade::compileString($case['php']);
        return '';
    }
    if ($operation === 'provider-provides') {
        return jsonText($provider->provides());
    }
    if ($operation === 'engine-resolver') {
        $factory->flushState();
        $factory->flushStateIfDoneRendering();
        return get_class($factory->getEngineFromStringKey($setup['engine'] ?? 'stringblade'));
    }
    if ($operation === 'provider-bindings') {
        return jsonText(array_map(static fn ($id) => get_class(app($id)), [
            'view', 'view.finder', 'blade.compiler', 'view.engine.resolver', 'stringblade.compiler',
        ]));
    }
    if ($operation === 'file-expiry') {
        $file = $factory->getFinder()->find('page');
        $blade = ($setup['direct_compiler'] ?? false)
            ? new \Wpb\String_Blade_Compiler\Compilers\BladeCompiler(app('files'), config('view.compiled'))
            : app('blade.compiler');
        $facts['compiler'] = get_class($blade);
        if ($setup['direct_compiler'] ?? false) {
            $blade->compile($file);
            ageFile($blade->getCompiledPath($file), 0, time() + 10);
            $fresh = $blade->isExpired($file);
            $blade->setForceTemplateRecompile(true);
            $facts['expired'] = ['fresh' => $fresh, 'forced' => $blade->isExpired($file)];
            return $factory->make('page')->render();
        }
        $blade->setForceTemplateRecompile(true);
        return $factory->make('page')->render();
    }
    if ($operation === 'compile-string') {
        return $compiler->compileString($case['php']);
    }
    if ($operation === 'random-path') {
        $viewData = new stdClass;
        $first = $compiler->getCompiledPath($viewData);
        return jsonText([
            'key_length' => strlen($viewData->cache_key),
            'same_path' => $first === $compiler->getCompiledPath($viewData),
            'path_uses_key' => basename($first) === sha1($viewData->cache_key).'.php',
        ]);
    }

    $view = $factory->make($input, $data, $setup['merge_data'] ?? []);
    $viewData = (new ReflectionProperty($view, 'view'))->getValue($view);
    $path = $compiler->getCompiledPath($viewData);

    foreach ($setup['observe'] ?? [] as $fact) {
        $facts[$fact] = match ($fact) {
            'name' => $view->getName(),
            'key' => $viewData->cache_key,
            'compiled' => basename($path),
            'effective_ttl' => $viewData->secondsTemplateCacheExpires,
            'autoload' => config('blade.autoload_custom_directives'),
            'template' => $view->getViewTemplate(),
            default => throw new OracleFailure("Unknown fact $fact"),
        };
    }

    if ($operation === 'expiry') {
        if (isset($setup['age'])) {
            $compiler->compile($viewData);
            ageFile($path, $setup['age'], $now);
        }
        if ($setup['compiler_default_ttl'] ?? false) {
            unset($viewData->secondsTemplateCacheExpires);
        }
        $compiler->setForceTemplateRecompile($setup['force'] ?? false);
        $facts['expired'] = ['checked' => $compiler->isExpired($viewData)];
        if ($setup['compiler_default_ttl'] ?? false) {
            $facts['effective_ttl'] = $viewData->secondsTemplateCacheExpires;
        }
        return $view->render();
    }
    if ($operation === 'reuse') {
        $facts['first'] = $view->render();
        ageFile($path, $setup['age'], $now);
        $compiler->setForceTemplateRecompile($setup['force'] ?? false);
        $facts['expired'] = ['before_second' => $compiler->isExpired($viewData)];
        $input['template'] = $setup['second_php'];
        return $factory->make($input, $data)->render();
    }
    if ($operation === 'compile' || $operation === 'stored-compile') {
        if ($operation === 'stored-compile') {
            $compiler->setViewData($viewData);
            $compiler->compile();
        } else {
            $compiler->compile($viewData);
        }
        $facts['compiler_path'] = $compiler->getPath();
        return file_get_contents($path);
    }
    if ($operation === 'compiler-path') {
        $compiler->setPath($setup['path']);
        return $compiler->getPath();
    }
    if ($operation === 'with') {
        $view->with($setup['with'])->withWord('fluent');
    } elseif ($operation === 'with-errors') {
        $view->withErrors($setup['errors']);
    } elseif ($operation === 'array-access') {
        $facts['array_access'] = arrayAccess($view);
    } elseif ($operation === 'get-data') {
        $facts['view_data'] = $view->getData();
    } elseif ($operation === 'magic-call') {
        $view->unknownOracleMethod();
    } elseif ($operation === 'timestamp') {
        return jsonText([$view->is_timestamp('42'), $view->is_timestamp('4.2')]);
    } elseif ($operation === 'echo-format') {
        $facts['has_set_content_tags_escaped'] = method_exists($compiler, 'setContentTagsEscaped');
    } elseif ($operation === 'delete-flag') {
        $engine->setDeleteViewCacheAfterRender();
        $facts['flag'] = $engine->deleteViewCacheAfterRender;
    }

    $out = match ($operation) {
        'engine-get' => $engine->get($viewData, $data),
        'to-string' => (string) $view,
        'render-sections' => jsonText($view->renderSections()),
        default => $view->render(),
    };
    if (isset($setup['templateRefKey'])) {
        $facts['compiled_source'] = file_get_contents($path);
    }
    if ($operation === 'delete-flag') {
        $facts['compiled_still_exists'] = is_file($path);
    }
    return $out;
}

function dbCase(array $case, array &$facts): string
{
    $setup = $case['setup'] ?? [];
    $options = $case['options'] ?? [];
    $operation = $setup['operation'] ?? 'render';
    foreach (array_intersect_key($options, array_flip(['cache', 'model_default_field', 'model_property'])) as $name => $value) {
        config(["db-blade-compiler.$name" => $value]);
    }

    $fileBlade = app('blade.compiler');
    if ($operation === 'copy-directive') {
        $fileBlade->directive('oracleUpper', static fn ($value) => "<?php echo strtoupper($value); ?>");
    }
    if ($operation === 'copy-extension-tags') {
        // The stock Laravel file compiler exposes these properties but has no tag setters.
        (new ReflectionProperty($fileBlade, 'contentTags'))->setValue($fileBlade, ['<<', '>>']);
        $fileBlade->extend(static fn ($value) => str_replace('ORIGINAL', 'EXTENDED', $value));
    }
    $compiler = app(DbBladeCompiler::class);
    if ($operation === 'late-directive') {
        $compiler->directive('oracleUpper', static fn ($value) => "<?php echo strtoupper($value); ?>");
    }

    $model = (new OracleModel)->setTable($case['model']['table']);
    $attributes = array_intersect_key($case['model'], array_flip(['id', 'updated_at'])) + $case['model']['fields'];
    if (is_array($attributes['id'] ?? null)) {
        $attributes['primaryKey'] = $attributes['id'];
        unset($attributes['id']);
    }
    $model->setRawAttributes($attributes);
    $property = config('db-blade-compiler.model_property');
    $field = $options['field'] ?? $options['content_field'] ?? config('db-blade-compiler.model_default_field');
    // Direct compiler calls need the property. Leave the actual view to set it itself.
    $model->$property = $field;
    $path = $compiler->getCompiledPath($model);
    unset($model->$property);
    if (is_file($path)) {
        throw new OracleFailure("A previous case left its compiled file: $path");
    }

    try {
        $provider = app()->getProvider(DbBladeCompilerServiceProvider::class);
        $data = $case['data'];
        $view = DbView::make($model, $data, $setup['merge_data'] ?? [], $options['content_field'] ?? null);
        if (isset($options['field'])) {
            $view->field($options['field']);
        }
        if (isset($setup['with'])) {
            $view->with($setup['with'])->withWord('fluent');
        }
        if ($operation === 'nest') {
            $view->nest('fragment', 'fragment', $data);
        } elseif ($operation === 'array-access') {
            $facts['array_access'] = arrayAccess($view);
        } elseif ($operation === 'gather-data') {
            $facts['gathered'] = array_intersect_key($view->gatherData(), $setup['shared'] ?? []);
        } elseif ($operation === 'provider') {
            $facts['singleton'] = $view === app('dbview') && $view === app(DbViewInstance::class);
            $facts['defaults'] = config('db-blade-compiler');
        } elseif ($operation === 'facade') {
            $facts['facade_root'] = get_class(DbView::getFacadeRoot());
        } elseif ($operation === 'provider-compiler') {
            $facts['fresh_binding'] = $compiler !== app(DbBladeCompiler::class);
            $facts['storage_path'] = str_replace(__DIR__, '<base>', dirname($path));
        } elseif ($operation === 'provider-publishes') {
            $paths = $provider::pathsToPublish($provider::class);
            $facts['publishes'] = array_map(static fn ($path) => str_replace(__DIR__, '<base>', $path), array_values($paths));
        } elseif ($operation === 'provider-provides') {
            $facts['provides'] = $provider->provides();
        } elseif ($operation === 'compiler-null') {
            $compiler->compile(null);
            $facts['compiled_exists'] = is_file($path);
        }

        if (in_array($operation, ['expiry', 'reuse', 'compile'], true)) {
            $model->$property = $field;
            if ($operation === 'expiry') {
                $facts['expired'] = ['missing' => $compiler->isExpired($model)];
            }
            if ($operation === 'compile') {
                $compiler->compile($model);
                $facts['compiled_source'] = file_get_contents($path);
            }
            unset($model->$property);
        }
        foreach ($setup['observe'] ?? [] as $fact) {
            $facts[$fact] = match ($fact) {
                'key', 'compiled' => basename($path),
                default => throw new OracleFailure("Unknown fact $fact"),
            };
        }
        $callback = match ($setup['callback'] ?? null) {
            'wrap' => static fn ($view, $out) => ($view instanceof DbViewInstance ? '[' : '?').$out.']',
            'falsey' => static fn ($view, $out) => '0',
            null => null,
        };
        $out = $view->render($callback);
        if (in_array($operation, ['expiry', 'reuse'], true)) {
            // Fixed timestamp for DB dates; its expiry check compares two timestamps, not time().
            ageFile($path, $setup['age'] ?? 10, Carbon::now()->timestamp);
            $facts['expired']['compiled'] = $compiler->isExpired($model);
        }
        if ($operation === 'reuse') {
            $facts['first'] = $out;
            $model->$field = $setup['second_php'];
            $out = $view->render();
        }
        if ($operation === 'model-property') {
            $facts['model_property'] = $model->$property;
        }
        if ($operation === 'storage-directory') {
            $facts['compiled_exists'] = is_file($path);
        }
        return $out;
    } finally {
        if (is_file($path)) {
            unlink($path);
        }
    }
}

function runCase(string $group, string $tmp, array $case): array
{
    $setup = $case['setup'] ?? [];
    // An expected exception must belong to the case, not to the application bootstrap.
    $app = boot($tmp, $setup, $group === 'db');
    $facts = [];
    try {
        $provider = registerStringEngine($app, $tmp, $setup);
        if (($setup['operation'] ?? null) === 'missing-directory') {
            $app->useStoragePath("$tmp/no-db-storage");
        }
    } catch (\Illuminate\Contracts\Container\BindingResolutionException|InvalidArgumentException $error) {
        if (!($setup['expect_provider_error'] ?? false)) {
            throw $error;
        }
        return ['error' => normalizedError($error, $tmp)];
    }
    setupViews($case, $tmp);
    try {
        $out = $group === 'db' ? dbCase($case, $facts) : stringCase($case, $provider, $facts);
        return ['out' => $out] + $facts;
    } catch (Throwable $error) {
        if (!($case['expect_error'] ?? false) || $error instanceof OracleFailure) {
            throw $error;
        }
        return ['error' => normalizedError($error, $tmp)] + $facts;
    }
}

function normalizedError(Throwable $error, string $tmp): array
{
    $message = str_replace(
        ["$tmp/bootstrap", "$tmp/compiled", $tmp, __DIR__],
        ['<tmp>', '<tmp>', '<tmp>', '<base>'],
        $error->getMessage(),
    );
    return ['class' => get_class($error), 'message' => $message];
}

function runChild(string $group, stdClass $case): array
{
    $tmp = sys_get_temp_dir().'/oxblade-string-'.bin2hex(random_bytes(12));
    makeDirectory($tmp);
    try {
        $process = proc_open([PHP_BINARY, __FILE__, $group, $tmp], [
            0 => ['pipe', 'r'], 1 => ['file', "$tmp/stdout", 'w'], 2 => ['file', "$tmp/stderr", 'w'],
        ], $pipes);
        if (!is_resource($process)) {
            throw new RuntimeException('Cannot start the PHP case process');
        }
        fwrite($pipes[0], jsonText($case));
        fclose($pipes[0]);
        $status = proc_close($process);
        $out = file_get_contents("$tmp/stdout");
        $error = file_get_contents("$tmp/stderr");
        if ($status === 1 && $error === '' && ($case->setup->expect_exit ?? null) === 1 && $out !== '') {
            return ['out' => $out, 'exit' => $status];
        }
        if ($status !== 0 || $error !== '' || isset($case->setup->expect_exit)) {
            throw new RuntimeException("Child PHP exited $status\n$error$out");
        }
        $result = json_decode($out, true, flags: JSON_THROW_ON_ERROR);
        if (isset($result['error']) !== ($case->expect_error ?? false)) {
            throw new RuntimeException('Expected PHP to throw, but it returned '.jsonText($result));
        }
        return $result;
    } finally {
        (new Filesystem)->deleteDirectory($tmp);
    }
}

function generate(): void
{
    $packages = [];
    foreach (InstalledVersions::getInstalledPackages() as $package) {
        if ($package !== InstalledVersions::getRootPackage()['name'] && InstalledVersions::getInstallPath($package) !== null) {
            $packages[$package] = InstalledVersions::getPrettyVersion($package);
        }
    }
    ksort($packages);
    $provenance = ['generator' => 'conformance/php/generate.php', 'php' => PHP_VERSION, 'packages' => $packages];
    $dbDirectories = [];
    $seen = [];
    $fixtures = [];
    try {
        foreach (['storage', 'storage/app', 'storage/app/db-blade-compiler', 'storage/app/db-blade-compiler/views'] as $name) {
            $directory = __DIR__.'/'.$name;
            if (!is_dir($directory)) {
                makeDirectory($directory);
                $dbDirectories[] = $directory;
            }
        }
        foreach (GROUPS as $group) {
            $cases = json_decode(file_get_contents(__DIR__."/../cases/$group.json"), false, flags: JSON_THROW_ON_ERROR);
            $results = [];
            foreach ($cases as $case) {
                $id = $case->id;
                if (isset($seen[$id]) || !($case->data instanceof stdClass)) {
                    throw new OracleFailure("Duplicate case or invalid data object: $id");
                }
                $seen[$id] = true;
                try {
                    $results[$id] = runChild($group, $case);
                } catch (Throwable $error) {
                    throw new RuntimeException("$id: ".$error->getMessage(), previous: $error);
                }
            }
            $fixtures[$group] = ['generated_by' => $provenance, 'cases' => $results];
        }
    } finally {
        foreach (array_reverse($dbDirectories) as $directory) {
            rmdir($directory);
        }
    }
    foreach ($fixtures as $group => $fixture) {
        writeFile(__DIR__."/../fixtures/$group.json", jsonText($fixture, JSON_PRETTY_PRINT)."\n");
    }
}

try {
    if ($argc === 3 && in_array($argv[1], GROUPS, true)) {
        $case = json_decode(stream_get_contents(STDIN), true, flags: JSON_THROW_ON_ERROR);
        echo jsonText(runCase($argv[1], $argv[2], $case));
    } else {
        generate();
    }
} catch (Throwable $error) {
    fwrite(STDERR, get_class($error).': '.$error->getMessage()."\n");
    exit(2);
}
