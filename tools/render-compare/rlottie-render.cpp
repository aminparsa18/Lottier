// Times Samsung rlottie's rendering (reference/rlottie, MIT) through rlottie::Animation::renderSync,
// built with LOTTIE_THREAD off so it rasterizes on the calling thread, as Lottier and tlottie do.
//
// Same method, input and output as timing.rs (read it first):
// - first frame: rlottie::Animation::loadFromData with its model cache on, so the parse happens
//   once before timing and each run only builds the Animation (its renderer tree) from the cached
//   model, then renders the first frame; the Animation is destroyed outside the timed region;
// - steady frame: one Animation renders every frame once, then each run renders them in turn.
// One line per file, flushed as it goes:
//     path \t bytes \t ok \t steady_best_ns \t runs \t steady_median_ns \t first_best_ns \t first_median_ns \t alpha
#include <rlottie.h>
#include <algorithm>
#include <chrono>
#include <cstdio>
#include <fstream>
#include <sstream>
#include <string>
#include <vector>

using Clock = std::chrono::steady_clock;

struct File {
    std::string path, data;
    size_t width, height;
    std::vector<size_t> frames;
};

template <class F>
static void best(std::vector<Clock::duration> &times, F f, Clock::duration &fastest, size_t &runs,
                 Clock::duration &median) {
    times.clear();
    auto start = Clock::now();
    while (times.size() < 5 || Clock::now() - start < std::chrono::milliseconds(30)) {
        times.push_back(f());
    }
    fastest = *std::min_element(times.begin(), times.end());
    auto mid = times.begin() + times.size() / 2;
    std::nth_element(times.begin(), mid, times.end());
    median = *mid;
    runs = times.size();
}

static long long ns(Clock::duration d) {
    return (long long)std::chrono::duration_cast<std::chrono::nanoseconds>(d).count();
}

int main(int argc, char **argv) {
    if (argc < 2) { std::fprintf(stderr, "usage: rlottie-render <render-list.txt>\n"); return 2; }
    std::ifstream list(argv[1]);
    std::vector<File> files;
    for (std::string line; std::getline(list, line);) {
        if (line.empty()) continue;
        std::istringstream fields(line);
        File file;
        std::string w, h, frames;
        std::getline(fields, file.path, '\t');
        std::getline(fields, w, '\t');
        std::getline(fields, h, '\t');
        std::getline(fields, frames, '\t');
        file.width = std::stoul(w);
        file.height = std::stoul(h);
        std::istringstream fs(frames);
        for (std::string f; fs >> f;) file.frames.push_back(size_t(std::stod(f)));
        std::ifstream in(file.path, std::ios::binary);
        if (!in) { std::fprintf(stderr, "%s: cannot read\n", file.path.c_str()); return 1; }
        std::stringstream ss; ss << in.rdbuf();
        file.data = ss.str();
        files.push_back(std::move(file));
    }
    std::vector<Clock::duration> times;
    times.reserve(1 << 16);
    std::vector<uint32_t> pixels;
    for (auto &file : files) {
        auto fail = [&] {
            std::printf("%s\t%zu\t0\t0\t0\t0\t0\t0\t0\n", file.path.c_str(), file.data.size());
            std::fflush(stdout);
        };
        // Cache on (last argument): the model is parsed here once and shared by the Animations
        // the first-frame runs build.
        auto anim = rlottie::Animation::loadFromData(file.data, file.path, "", true);
        if (!anim || file.frames.empty()) { fail(); continue; }
        size_t w = file.width, h = file.height;
        pixels.assign(w * h, 0);
        auto render = [&](rlottie::Animation &a, size_t frame) {
            rlottie::Surface surface(pixels.data(), w, h, w * 4);
            a.renderSync(frame, surface);
        };
        // What the first frame draws, then warm up.
        render(*anim, file.frames[0]);
        unsigned long long drawn = 0;
        for (uint32_t p : pixels) drawn += p >> 24;
        for (size_t f : file.frames) render(*anim, f);
        Clock::duration first_best, first_median, steady_best, steady_median;
        size_t runs;
        best(times, [&] {
            auto t = Clock::now();
            auto a = rlottie::Animation::loadFromData(file.data, file.path, "", true);
            render(*a, file.frames[0]);
            auto d = Clock::now() - t;
            a.reset();
            return d;
        }, first_best, runs, first_median);
        auto n = Clock::duration::rep(file.frames.size());
        best(times, [&] {
            auto t = Clock::now();
            for (size_t f : file.frames) render(*anim, f);
            return (Clock::now() - t) / n;
        }, steady_best, runs, steady_median);
        std::printf("%s\t%zu\t1\t%lld\t%zu\t%lld\t%lld\t%lld\t%llu\n", file.path.c_str(),
                    file.data.size(), ns(steady_best), runs, ns(steady_median), ns(first_best),
                    ns(first_median), drawn);
        std::fflush(stdout);
    }
}
