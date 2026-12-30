use std::path::{Path, PathBuf};
use std::sync::mpsc::SyncSender;
use std::sync::Arc;
use std::time::Duration;

use glam::{Mat4, Vec2, Vec3};
use winit::dpi::PhysicalSize;
use winit::window::{CursorGrabMode, Window};

use crate::animation::Animator;
use crate::app::HIDDEN_FRAME;
use crate::audio::{Audio, Sound};
use crate::lights::LightSystem;
use crate::particles::ParticleSystem;
use crate::post::PostSettings;
use crate::render::{DrawList, GrassList, Renderer, Scene, ScreenshotDone};
use crate::time::FixedTimestep;
use crate::ui_focus::UiFocus;
use crate::{
    load_animated_gltf, load_gltf, AnimatedModel, AnimatedModelData, Atmosphere, Bloom, Camera,
    Cloudscape, Color, CpuTimes, DisplayInfo, EffectLook, EffectPicture, EffectShape, Effects,
    Emitter, FilmFrame, Grass, GrassPatch, GrassPlant, GrassStyle, GrassView, Input, Light,
    LightLevels, Lighting, LocalLight, LocalLightStats, LocalLighting, Mesh, MeshData, ModelError,
    Night, NightLook, PartTimes, ParticleStyle, Plume, PointLight, PostTimes, Projected, Ray,
    RenderStats, RibbonPoint, ShadowQuality, Sky, SoundError, Surroundings, SurroundingsStats,
    Water, Waves, Weather, Wind,
};

/// Default for [`Context::set_shadow_radius`].
const SHADOW_RADIUS: f32 = 40.0;

/// Default for [`Context::set_frame_interval`]: 500 frames per second.
const FRAME_INTERVAL: Duration = Duration::from_millis(2);
/// More than 1000 frames per second only heat the room.
const SHORTEST_FRAME_INTERVAL: Duration = Duration::from_millis(1);

/// The engine as seen by the game: handed to every [`App`](crate::App)
/// callback. Screen positions and sizes are in UI points, origin top left.
pub struct Context {
    window: Arc<Window>,
    pub(crate) renderer: Renderer,
    pub(crate) scene: Scene,
    pub(crate) egui: egui::Context,
    pub(crate) frame_input: Input,
    pub(crate) fixed_input: Input,
    pub(crate) in_fixed_update: bool,
    pub(crate) timestep: FixedTimestep,
    pub(crate) frame_dt: f32,
    pub(crate) elapsed: f64,
    pub(crate) cpu_times: CpuTimes,
    pub(crate) frame_interval: Duration,
    pub(crate) hidden_interval: Duration,
    pub(crate) frame_step: Option<Duration>,
    pub(crate) screenshots: Vec<PathBuf>,
    pub(crate) film: Option<SyncSender<FilmFrame>>,
    pub(crate) exit: bool,
    audio: Audio,
    ui_focus: UiFocus,
    cursor_captured: bool,
}

impl Context {
    pub(crate) fn new(
        window: Arc<Window>,
        renderer: Renderer,
        timestep: FixedTimestep,
        sound: bool,
    ) -> Self {
        let egui = egui::Context::default();
        // Otherwise Ctrl and +/- silently resize the whole game UI.
        egui.options_mut(|options| options.zoom_with_keyboard = false);
        Self {
            window,
            renderer,
            scene: Scene {
                camera: Camera::default(),
                light: Light::default(),
                sky: Color::hex(0x87b5d9),
                calculated_sky: None,
                night: None,
                cloudscape: None,
                atmosphere: Atmosphere::default(),
                effects: Effects::default(),
                surroundings: None,
                lighting: Lighting::default(),
                levels: LightLevels::default(),
                draws: DrawList::default(),
                grass: GrassList::default(),
                shadows: true,
                shadow_radius: SHADOW_RADIUS,
                shadow_quality: ShadowQuality::default(),
                show_cascades: false,
                levels_of_detail: true,
                forced_level: None,
                post: PostSettings::default(),
                particles: ParticleSystem::default(),
                surfaces: Default::default(),
                plumes: Default::default(),
                lights: LightSystem::default(),
                dim: 0.0,
                flash: [0.0; 4],
                water: None,
                weather: Weather::default(),
                lids: Vec::new(),
                contacts: Default::default(),
                unseen: false,
                fresh_clouds: false,
            },
            egui,
            frame_input: Input::default(),
            fixed_input: Input::default(),
            in_fixed_update: false,
            timestep,
            frame_dt: 0.0,
            elapsed: 0.0,
            cpu_times: CpuTimes::default(),
            frame_interval: FRAME_INTERVAL,
            hidden_interval: HIDDEN_FRAME,
            frame_step: None,
            screenshots: Vec::new(),
            film: None,
            exit: false,
            audio: Audio::open(sound),
            ui_focus: UiFocus::default(),
            cursor_captured: false,
        }
    }

    // --- Time -------------------------------------------------------------

    /// Seconds between the previous frame and this one.
    pub fn frame_dt(&self) -> f32 {
        self.frame_dt
    }

    /// Seconds between two fixed updates (constant).
    pub fn fixed_dt(&self) -> f32 {
        self.timestep.step().as_secs_f32()
    }

    /// How far the present is between the last fixed update (0) and the next
    /// one (1). In `frame`, draw at `previous.lerp(current, alpha)`.
    pub fn alpha(&self) -> f32 {
        self.timestep.alpha()
    }

    /// Seconds since start, as of the beginning of this frame.
    pub fn elapsed(&self) -> f64 {
        self.elapsed
    }

    /// Waits for the monitor before showing a frame, which limits the frame
    /// rate to its refresh rate and avoids torn pictures. Starts as
    /// [`AppConfig::vsync`](crate::AppConfig::vsync).
    pub fn set_vsync(&mut self, vsync: bool) {
        self.renderer.set_vsync(vsync);
    }

    /// Shortest time from one frame to the next, with and without vsync; 2 ms
    /// at the start. Less than 1 ms counts as 1 ms.
    pub fn set_frame_interval(&mut self, interval: Duration) {
        self.frame_interval = interval.max(SHORTEST_FRAME_INTERVAL);
    }

    /// The same while the window cannot be drawn to; 16 ms at the start. For
    /// measuring in a hidden window: the graphics device saves power when it has
    /// little to do, and then takes longer for the same work.
    pub fn set_hidden_frame_interval(&mut self, interval: Duration) {
        self.hidden_interval = interval.max(SHORTEST_FRAME_INTERVAL);
    }

    /// From the next frame on every frame counts as this long, however long it
    /// really takes: for films. `None`: time is real again.
    pub fn set_frame_step(&mut self, step: Option<Duration>) {
        self.frame_step = step;
    }

    // --- Input ------------------------------------------------------------

    /// Keyboard and mouse as seen by the running callback; see [`Input`].
    pub fn input(&self) -> &Input {
        if self.in_fixed_update {
            &self.fixed_input
        } else {
            &self.frame_input
        }
    }

    /// The mouse belongs to the UI: it is over a window or a drag began on
    /// one. Do not treat clicks as clicks into the world. A drag that began in
    /// the world stays the game's even while it crosses a window.
    ///
    /// Constant during a frame, based on the UI drawn in the previous one.
    /// Text painted with a painter (nameplates) does not count as UI.
    pub fn ui_wants_pointer(&self) -> bool {
        self.ui_focus.pointer
    }

    /// A text field has the keyboard: do not treat keys as game controls.
    /// Constant during a frame, so the Enter that submits a text field is
    /// still reported as belonging to the UI.
    pub fn ui_wants_keyboard(&self) -> bool {
        self.ui_focus.keyboard
    }

    /// Hides the cursor and holds it in place, for turning the camera with
    /// [`Input::mouse_delta`]. Released automatically when focus is lost.
    pub fn set_cursor_captured(&mut self, captured: bool) {
        if self.cursor_captured == captured {
            return;
        }
        let result = if captured {
            self.window
                .set_cursor_grab(CursorGrabMode::Locked)
                .or_else(|_| self.window.set_cursor_grab(CursorGrabMode::Confined))
        } else {
            self.window.set_cursor_grab(CursorGrabMode::None)
        };
        if let Err(error) = result {
            tracing::warn!(%error, "cannot change the cursor grab");
        }
        self.window.set_cursor_visible(!captured);
        self.cursor_captured = captured;
    }

    pub fn cursor_captured(&self) -> bool {
        self.cursor_captured
    }

    // --- UI ---------------------------------------------------------------

    /// The egui context (a cheap handle, so it does not borrow `self`). Use it
    /// inside `frame` only.
    pub fn egui(&self) -> egui::Context {
        self.egui.clone()
    }

    /// Window size in UI points.
    pub fn viewport(&self) -> Vec2 {
        let (width, height) = self.renderer.frame_size();
        Vec2::new(width as f32, height as f32) / self.pixels_per_point()
    }

    /// Physical pixels per UI point: the system's display scaling times
    /// egui's zoom factor.
    pub fn pixels_per_point(&self) -> f32 {
        egui_winit::pixels_per_point(&self.egui, &self.window)
    }

    // --- Scene ------------------------------------------------------------

    /// Loads a `.gltf`/`.glb` file; see [`load_gltf`](crate::load_gltf) for
    /// what is supported.
    pub fn load_model(&self, path: impl AsRef<Path>) -> Result<Mesh, ModelError> {
        self.create_mesh(&load_gltf(path)?)
    }

    /// Uploads a mesh. Do this once and keep the [`Mesh`], not every frame.
    pub fn create_mesh(&self, data: &MeshData) -> Result<Mesh, ModelError> {
        self.renderer.create_mesh(data)
    }

    /// Loads a `.gltf`/`.glb` file with its skeleton and animation clips; see
    /// [`load_animated_gltf`](crate::load_animated_gltf). Do this once per
    /// model, not per character.
    pub fn load_animated_model(&self, path: impl AsRef<Path>) -> Result<AnimatedModel, ModelError> {
        self.create_animated_model(&load_animated_gltf(path)?)
    }

    /// For a thread that loads: a mesh is prepared for longer than it is uploaded, the more
    /// so the first time, when its textures are compressed. Grass can be made with it too.
    pub fn uploads(&self) -> crate::Uploads {
        self.renderer.uploads()
    }

    /// Water, clouds, rain and smoke with a body need something that is only made when they are first drawn,
    /// which takes some tenths of a second altogether. This has it made on threads now, for
    /// whoever will show a landscape in a moment and must not stop for it. `water`: how it
    /// is going to be drawn.
    pub fn make_ahead(&mut self, water: crate::WaterQuality) {
        self.renderer.make_ahead(water);
    }

    /// Uploads an animated model that was loaded before, for example on
    /// another thread.
    pub fn create_animated_model(
        &self,
        data: &AnimatedModelData,
    ) -> Result<AnimatedModel, ModelError> {
        self.renderer.create_animated_model(data)
    }

    /// Draws a mesh in this frame. Call from `frame`: the list starts empty
    /// each frame. `look` is a colour that multiplies the mesh's own ones
    /// ([`Color::WHITE`] leaves them as they are).
    ///
    /// All draws of the same [`Mesh`] become one draw call, and instances
    /// outside the view are skipped, so drawing thousands of trees this way
    /// is fine.
    pub fn draw(&mut self, mesh: &Mesh, transform: Mat4, look: Color) {
        self.scene.draws.add(mesh, [(transform, look)]);
    }

    /// The same as calling [`draw`](Self::draw) for every instance, a little
    /// faster: for forests, grass and the like, whose transforms the game
    /// keeps in a list.
    pub fn draw_instanced(
        &mut self,
        mesh: &Mesh,
        instances: impl IntoIterator<Item = (Mat4, Color)>,
    ) {
        self.scene.draws.add(mesh, instances);
    }

    /// Draws an animated model in the animator's current pose. The animator
    /// must have been created from the same model; otherwise nothing is drawn
    /// and an error is logged.
    pub fn draw_animated(
        &mut self,
        model: &AnimatedModel,
        animator: &Animator,
        transform: Mat4,
        look: Color,
    ) {
        if !Arc::ptr_eq(model.rig(), animator.rig()) {
            tracing::error!("draw_animated: the animator belongs to another model");
            return;
        }
        let joints = animator.skinning();
        self.scene
            .draws
            .add_animated(model.mesh(), joints, transform, look);
    }

    /// Uploads a kind of grass. `crates/engine/GRASS.md` describes how to use
    /// grass.
    pub fn create_grass(&self, style: &GrassStyle) -> Result<Grass, ModelError> {
        self.renderer.create_grass(style)
    }

    /// Uploads the grass of a piece of ground, about 8 by 8 metres. It stays on
    /// the graphics device; do this once.
    pub fn create_grass_patch(
        &self,
        grass: &Grass,
        plants: &[GrassPlant],
    ) -> Result<GrassPatch, ModelError> {
        self.renderer.create_grass_patch(grass, plants)
    }

    /// Draws a patch in this frame, with this part of its plants (0 to 1).
    /// Patches that are out of sight or too far away cost next to nothing.
    pub fn draw_grass(&mut self, patch: &GrassPatch, density: f32) {
        self.scene.grass.add(patch, density);
    }

    /// How far grass is drawn. Stays in effect until changed.
    pub fn set_grass_view(&mut self, view: GrassView) {
        self.scene.grass.view = view;
    }

    pub fn grass_view(&self) -> GrassView {
        self.scene.grass.view
    }

    /// The wind in the grass. Stays in effect until changed.
    pub fn set_wind(&mut self, wind: Wind) {
        self.scene.grass.wind = wind;
    }

    pub fn wind(&self) -> Wind {
        self.scene.grass.wind
    }

    /// Bodies that push grass aside: where they stand, and a radius in metres.
    /// Of more than [`GRASS_PUSHERS`](crate::GRASS_PUSHERS) the closest to the
    /// camera count. Stays in effect until changed, so call it every frame.
    pub fn set_grass_pushers(&mut self, pushers: impl IntoIterator<Item = (Vec3, f32)>) {
        let usable = |(at, radius): &(Vec3, f32)| at.is_finite() && *radius > 0.0;
        self.scene.grass.pushers.clear();
        let pushers = pushers.into_iter().filter(usable);
        self.scene.grass.pushers.extend(pushers);
    }

    /// Stays in effect until changed. The projection helpers below use it, so
    /// set the camera before calling them.
    pub fn set_camera(&mut self, camera: Camera) {
        self.scene.camera = camera;
    }

    pub fn camera(&self) -> &Camera {
        &self.scene.camera
    }

    pub fn set_light(&mut self, light: Light) {
        self.scene.light = light;
    }

    /// Switches the lighting effects. Takes effect with the next frame and
    /// stays until changed.
    pub fn set_effects(&mut self, effects: Effects) {
        self.scene.effects = effects;
    }

    pub fn effects(&self) -> Effects {
        self.scene.effects
    }

    /// The light of the sky, the fog and the exposure of the current scene.
    /// Stays in effect until changed.
    pub fn set_atmosphere(&mut self, atmosphere: Atmosphere) {
        self.scene.atmosphere = atmosphere;
    }

    pub fn atmosphere(&self) -> Atmosphere {
        self.scene.atmosphere
    }

    /// Glow around very bright things; `None`, as at the start, is without.
    /// Stays in effect until changed. See `crates/engine/POST.md`.
    pub fn set_bloom(&mut self, bloom: Option<Bloom>) {
        self.scene.post.bloom = bloom.and_then(Bloom::checked);
    }

    pub fn bloom(&self) -> Option<Bloom> {
        self.scene.post.bloom
    }

    /// How bright surfaces with [`Vertex::glow`](crate::Vertex::glow) are. 1, as
    /// at the start, shows their colours as they are; 4 to 8 makes them glow
    /// with [`set_bloom`](Self::set_bloom). Stays in effect until changed.
    pub fn set_emissive_strength(&mut self, strength: f32) {
        if strength.is_finite() && strength >= 0.0 {
            self.scene.post.emissive = strength;
        }
    }

    pub fn emissive_strength(&self) -> f32 {
        self.scene.post.emissive
    }

    /// Starts something that emits particles all the time: a chimney, a torch,
    /// a portal. `place` says where it is and what is up for it (its Y axis).
    /// It emits until the [`Emitter`] is dropped. See
    /// `crates/engine/PARTICLES.md`.
    pub fn create_emitter(&mut self, style: &ParticleStyle, place: Mat4) -> Emitter {
        self.scene.particles.create_emitter(style, place)
    }

    /// Moves an emitter, for example with the hand that holds the torch. What
    /// it has emitted stays where it is.
    pub fn place_emitter(&mut self, emitter: &Emitter, place: Mat4) {
        self.scene.particles.place(emitter, place);
    }

    /// Pauses an emitter; what it has emitted lives on.
    pub fn set_emitting(&mut self, emitter: &Emitter, emitting: bool) {
        self.scene.particles.set_emitting(emitter, emitting);
    }

    /// This many particles at once: a hit, a spell that strikes. Call it once.
    pub fn burst(&mut self, style: &ParticleStyle, place: Mat4, count: u32) {
        self.scene.particles.burst(style, place, count);
    }

    /// Removes all particles at once, for another scene. Emitters begin anew.
    pub fn clear_particles(&mut self) {
        self.scene.particles.clear();
    }

    /// The time in seconds at which particles are shown, instead of
    /// [`elapsed`](Self::elapsed): the same calls with the same times always
    /// give the same picture. Set it before the first particles.
    pub fn set_particle_time(&mut self, time: Option<f64>) {
        self.scene.particles.set_time(time);
    }

    /// Alive at the moment, in view or not.
    pub fn particle_count(&self) -> usize {
        self.scene.particles.len()
    }

    /// Uploads a picture for the surfaces of [`draw_effect`](Self::draw_effect)
    /// and [`draw_ribbon`](Self::draw_ribbon): `rgba` holds four bytes for each
    /// pixel, rows from the top, colours in sRGB. It repeats in both directions.
    /// Do this once and keep the [`EffectPicture`].
    ///
    /// A picture that is grey everywhere and has no alpha is a mask: its grey
    /// says how much is seen, and the colour comes from the
    /// [`EffectLook`]. See `crates/engine/EFFECTS.md`.
    pub fn create_effect_picture(
        &self,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> Result<EffectPicture, ModelError> {
        self.renderer.create_effect_picture((width, height), rgba)
    }

    /// The same from a PNG file, grey or coloured, with or without alpha.
    /// It is imported as the file says: see [`import::texture`](crate::import::texture).
    pub fn load_effect_picture(&self, path: impl AsRef<Path>) -> Result<EffectPicture, ModelError> {
        self.renderer.load_effect_picture(path.as_ref())
    }

    /// Draws a surface of light in this frame: a circle of runes, a beam, a
    /// shockwave, a dome. The shape has the radius 1; `transform` makes it
    /// larger, turns it and puts it in the world. Call from `frame`, for as long
    /// as it should be seen, and change the numbers of the look to let it move
    /// and end. It casts no light: see [`draw_light`](Self::draw_light).
    pub fn draw_effect(&mut self, shape: EffectShape, transform: Mat4, look: &EffectLook) {
        self.scene.surfaces.add(shape, transform, look);
    }

    /// Draws a ribbon in this frame: the trail of a blade. Each point is an
    /// edge across it, in the world; the game keeps the last ones, drops those
    /// that are too old and says with [`RibbonPoint::along`] how old each is.
    /// The strip between them is rounded. Fewer than two points draw nothing.
    pub fn draw_ribbon(&mut self, points: &[RibbonPoint], look: &EffectLook) {
        self.scene.surfaces.add_ribbon(points, look);
    }

    /// Draws a cloud of smoke with a body in this frame: the mushroom of a
    /// huge explosion, a puff that rolls. The camera looks into it and through
    /// its thin parts; the sun lights one side, and what burns inside glows
    /// through the gaps. `transform` puts the form in the world. Call from
    /// `frame`, for as long as it should be seen, and change the numbers to let
    /// it grow, roll and cool. Among particles and surfaces of light it counts
    /// as one place, where the transform puts it. It costs far more than they do: a
    /// few at a time, not hundreds.
    pub fn draw_plume(&mut self, transform: Mat4, plume: &Plume) {
        self.scene.plumes.add(transform, plume);
    }

    /// Whether smoke with a body is lit by local lights as well: the fire
    /// under it, a lantern beside it, the flash of a spell. Off at first. On, a
    /// cloud costs up to a third more where lights reach it, and nothing more
    /// where none does. They throw no shadows in it.
    pub fn set_plume_lights(&mut self, on: bool) {
        self.scene.plumes.lamps = on;
    }

    pub fn plume_lights(&self) -> bool {
        self.scene.plumes.lamps
    }

    /// A lantern, a fire, a portal: a light that shines until the
    /// [`LocalLight`] is dropped. Several hundred may exist; only those near a
    /// place cost something there. See `crates/engine/LIGHTS.md`.
    pub fn create_light(&mut self, light: PointLight) -> LocalLight {
        self.scene.lights.create(light)
    }

    /// Moves a light, for example with the hand that holds the torch.
    pub fn place_light(&mut self, light: &LocalLight, position: Vec3) {
        let place = |light: &mut PointLight| light.position = position;
        self.scene.lights.change(light, place);
    }

    /// Changes everything about a light. It stays the same light: it keeps its
    /// shadow and flickers on.
    pub fn change_light(&mut self, light: &LocalLight, to: PointLight) {
        self.scene.lights.change(light, |light| *light = to);
    }

    /// Switches a light off and on again.
    pub fn set_light_on(&mut self, light: &LocalLight, on: bool) {
        self.scene.lights.switch(light, on);
    }

    /// A light in this frame only, for what the game keeps a list of anyway,
    /// such as spells in flight. It has no shadows. Call from `frame`.
    pub fn draw_light(&mut self, light: PointLight) {
        self.scene.lights.draw(light);
    }

    /// Darkens the world in this frame, for a spell that draws the light to
    /// itself: 0 changes nothing, 1 leaves the scene black, and in between it
    /// is roughly how much darker the picture looks (at 0.5 about half as
    /// bright, for which a third of the light is left). Sun, moon, sky, clouds,
    /// ambient light and fog get darker, and with them everything they light.
    /// Local lights, glowing materials, surfaces of light and particles
    /// that shine by themselves stay as bright as they are, so they stand out.
    /// Call from `frame` for as long as it should last; of several calls in a
    /// frame the strongest counts. See `crates/engine/EFFECTS.md`.
    pub fn dim_scene(&mut self, amount: f32) {
        if amount.is_finite() {
            self.scene.dim = self.scene.dim.max(amount.clamp(0.0, 1.0));
        }
    }

    /// What [`dim_scene`](Self::dim_scene) was asked for in this frame so far.
    pub fn scene_dim(&self) -> f32 {
        self.scene.dim
    }

    /// Fills the whole picture of the world with light in this frame, like the
    /// white-out of a huge explosion: with 0 nothing happens, with 1 the
    /// picture is this colour and nothing else, and on the way there it is
    /// over-exposed, the bright parts first. Unlike a glowing surface it is
    /// not in the world, so nothing can stand in front of it: ground, things,
    /// sky and other effects are all covered. The interface is not. The colour
    /// is the one the screen shows at 1 (red, green and blue from 0 to 1; its
    /// alpha is not used). Call from `frame` for as long as it should last; of
    /// several calls in a frame the strongest counts, with its colour. See
    /// `crates/engine/EFFECTS.md`.
    pub fn flash_scene(&mut self, color: Color, amount: f32) {
        self.scene.flash = stronger_flash(self.scene.flash, color, amount);
    }

    /// What [`flash_scene`](Self::flash_scene) was asked for in this frame so
    /// far: the colour and the amount, 0 if nothing.
    pub fn scene_flash(&self) -> (Color, f32) {
        let [r, g, b, amount] = self.scene.flash;
        (Color::linear(r, g, b), amount)
    }

    /// A light that is bright at once and fades within these seconds: a spell
    /// that strikes. Call it once. It has no shadows.
    pub fn flash(&mut self, light: PointLight, seconds: f32) {
        self.scene.lights.flash(light, seconds);
    }

    /// Shadows of local lights, and how much daylight outshines them. Stays in
    /// effect until changed.
    pub fn set_local_lighting(&mut self, settings: LocalLighting) {
        self.scene.lights.settings = settings.checked();
    }

    pub fn local_lighting(&self) -> LocalLighting {
        self.scene.lights.settings
    }

    /// The time in seconds for the flicker and the flashes of local lights,
    /// instead of [`elapsed`](Self::elapsed): the same time always gives the
    /// same picture.
    pub fn set_light_time(&mut self, time: Option<f64>) {
        self.scene.lights.set_time(time);
    }

    /// What the local lights of the previous frame were.
    pub fn local_light_stats(&self) -> LocalLightStats {
        self.renderer.light_stats()
    }

    /// What stands in the current scene and does not move. From then on ambient
    /// light depends on how much of the sky is seen from a place, and what the sun
    /// lights throws light on what is around it ([`set_lighting`]). Stays in
    /// effect until changed; `None`, as at the start, is an open plain.
    ///
    /// The first frame with another one takes some milliseconds longer. Setting
    /// the same one again costs nothing. See `crates/engine/LIGHTS.md`.
    ///
    /// [`set_lighting`]: Self::set_lighting
    pub fn set_surroundings(&mut self, surroundings: Option<&Surroundings>) {
        self.scene.surroundings = surroundings.cloned();
    }

    /// This frame is behind a loading screen: what is worked out once for a scene may take
    /// longer in it. Draw the scene as well, or nothing is known of it.
    pub fn prepare_unseen(&mut self) {
        self.scene.unseen = true;
    }

    /// Whether the light of all that stands still was finished with the previous frame;
    /// see [`LocalLighting::still`]. Always without that.
    pub fn is_still_light_finished(&self) -> bool {
        self.renderer.is_still_light_finished()
    }

    /// How well ambient light follows the [`Surroundings`]. Stays in effect until
    /// changed. A change calculates everything anew, like another scene.
    pub fn set_lighting(&mut self, lighting: Lighting) {
        self.scene.lighting = lighting;
    }

    pub fn lighting(&self) -> Lighting {
        self.scene.lighting
    }

    /// Of the previous frame.
    pub fn surroundings_stats(&self) -> SurroundingsStats {
        self.renderer.surroundings_stats()
    }

    /// What the weather does to the light: factors on the sun and on the light of
    /// the sky. Can change in every frame. Stays in effect until changed. How the
    /// sky and the fog look is up to [`Sky`], and a flash is part of the
    /// [`Weather`]. See `crates/engine/LIGHTS.md`.
    pub fn set_light_levels(&mut self, levels: LightLevels) {
        self.scene.levels = levels.checked();
    }

    pub fn light_levels(&self) -> LightLevels {
        self.scene.levels
    }

    /// Whether the directional light casts shadows; on by default. Stays in
    /// effect until changed.
    pub fn set_shadows(&mut self, enabled: bool) {
        self.scene.shadows = enabled;
    }

    pub fn shadows(&self) -> bool {
        self.scene.shadows
    }

    /// How far shadows reach, in metres around a point somewhat ahead of the
    /// camera's target; 40 by default. They fade out towards the edge. A
    /// larger area gets coarser shadow edges. Only used with a single map:
    /// [`ShadowQuality::distance`] takes its place with cascades.
    pub fn set_shadow_radius(&mut self, metres: f32) {
        if metres.is_finite() && metres > 0.0 {
            self.scene.shadow_radius = metres;
        }
    }

    /// Pictures of models that are loaded from now on are without so many of
    /// their largest versions: 0, as at the start, for all of them, 1 for
    /// half the size and a quarter of the memory, 2 for a quarter of the
    /// size. Set it before anything is loaded: what is there stays as it is.
    pub fn set_texture_skip(&mut self, levels: u32) {
        self.renderer.set_texture_skip(levels.min(4));
    }

    /// How large the scene is drawn, in percent of each side of the frame: 100, as at
    /// the start, down to 50. It is made larger afterwards; the UI and screenshots
    /// always have the size of the frame, and so have all places in pixels here.
    pub fn set_render_scale(&mut self, percent: u32) {
        self.renderer.set_scale(percent.clamp(50, 100));
    }

    /// Samples for each pixel of the scene, which smooth the edges: 1 (steps), 2 or 4,
    /// as at the start. Another number makes much anew, in the next frame, which takes
    /// some tenths of a second: something for an options page. Before
    /// [`make_ahead`](Self::make_ahead) it costs least.
    pub fn set_samples(&mut self, samples: u32) {
        self.renderer.set_samples(samples);
    }

    /// What is used of [`set_samples`](Self::set_samples): 4 if 2 was asked for and
    /// the graphics card cannot do that.
    pub fn samples(&self) -> u32 {
        self.renderer.samples()
    }

    /// Sharpness and range of the shadows; [`ShadowQuality::SINGLE`] at the
    /// start. Stays in effect until changed. Changing the number of cascades or
    /// their resolution allocates new shadow maps, so do not do it every frame.
    pub fn set_shadow_quality(&mut self, quality: ShadowQuality) {
        self.scene.shadow_quality = quality.checked();
    }

    pub fn shadow_quality(&self) -> ShadowQuality {
        self.scene.shadow_quality
    }

    /// For development: colours everything by the shadow map it uses, from the
    /// closest one: red, green, blue, yellow. What has no shadows stays as it is.
    pub fn set_show_cascades(&mut self, show: bool) {
        self.scene.show_cascades = show;
    }

    /// Whether a mesh with many triangles is drawn with fewer of them where it
    /// is small in the picture. On from the start. The coarser levels are made
    /// when a mesh is created, and are chosen so that they are at most about a
    /// pixel off; switch it off to compare, with the triangles in
    /// [`render_stats`](Self::render_stats).
    pub fn set_levels_of_detail(&mut self, on: bool) {
        self.scene.forced_level = None;
        self.scene.levels_of_detail = on;
    }

    /// For development: draws every mesh at this level of detail (0 is the
    /// full one) or at its coarsest, however large it is in the picture.
    /// `None` and [`set_levels_of_detail`](Self::set_levels_of_detail) end it.
    pub fn force_level_of_detail(&mut self, level: Option<u32>) {
        self.scene.forced_level = level;
    }

    pub fn levels_of_detail(&self) -> bool {
        self.scene.levels_of_detail
    }

    /// What the previous frame drew, for performance displays.
    pub fn render_stats(&self) -> RenderStats {
        self.renderer.stats()
    }

    /// Counts more for [`render_stats`](Self::render_stats) and measures the
    /// time on the graphics device. Costs a little, so leave it off, as it is
    /// at first, while nobody looks at the numbers.
    pub fn set_detailed_stats(&mut self, detailed: bool) {
        self.renderer.set_detailed_stats(detailed);
    }

    /// The parts of [`GpuTimes::scene`](crate::GpuTimes::scene) that come after
    /// the meshes, while [`set_detailed_stats`](Self::set_detailed_stats) is on.
    pub fn post_times(&self) -> PostTimes {
        self.renderer.post_times()
    }

    /// Where the time of the previous frame went.
    pub fn cpu_times(&self) -> CpuTimes {
        self.cpu_times
    }

    /// The window and the graphics device. Asks the system, so not for every
    /// frame.
    pub fn display_info(&self) -> DisplayInfo {
        let monitor = self.window.current_monitor();
        let rate = monitor.and_then(|m| m.refresh_rate_millihertz());
        self.renderer
            .display_info(rate.map(|millihertz| millihertz as f32 / 1000.0))
    }

    /// Colour of the sky, with fog only high above the horizon; see
    /// [`Atmosphere::fog_color`].
    pub fn set_sky_color(&mut self, color: Color) {
        self.scene.sky = color;
    }

    /// A calculated sky for the current scene. Ambient light, reflections and the colour of the fog come from it, instead of
    /// from [`set_sky_color`](Self::set_sky_color) and the colours of the
    /// [`Atmosphere`]. `None`, as at the start, is the plain sky. Stays in
    /// effect until changed. `crates/engine/SKY.md` describes how to use it.
    ///
    /// Setting the same one again costs nothing. A sun that moves slowly is
    /// followed a few frames behind; any other change is calculated at once,
    /// which takes some milliseconds.
    pub fn set_sky(&mut self, sky: Option<Sky>) {
        self.scene.calculated_sky = sky;
    }

    pub fn sky(&self) -> Option<Sky> {
        self.scene.calculated_sky
    }

    /// Stars and the moon for the calculated sky, and where its sun is; it does
    /// nothing without a [`set_sky`](Self::set_sky). `None`, as at the start, is
    /// a night without them, and a sun where the [`Light`] comes from. Stays in
    /// effect until changed. Does not change the light: see
    /// [`Night::main_light`].
    pub fn set_night(&mut self, night: Option<Night>) {
        self.scene.night = night;
    }

    /// Clouds with a thickness for the calculated sky, instead of a flat layer,
    /// and their shadows on the ground; it does nothing without a
    /// [`set_sky`](Self::set_sky), whose [`Clouds`](crate::Clouds) say how many
    /// there are. `None`, as at the start, is the flat layer. Stays in effect until
    /// changed. The first time takes some milliseconds: set it while loading.
    pub fn set_cloudscape(&mut self, cloudscape: Option<Cloudscape>) {
        self.scene.cloudscape = cloudscape;
    }

    pub fn cloudscape(&self) -> Option<Cloudscape> {
        self.scene.cloudscape
    }

    /// How long the graphics device worked on some parts of one of the last frames, all
    /// from the same one. Zero without
    /// [`set_detailed_stats`](Self::set_detailed_stats).
    pub fn part_times(&self) -> PartTimes {
        self.renderer.part_times()
    }

    /// How long the graphics device calculated clouds in one of the last frames:
    /// a part of [`GpuTimes::scene`](crate::GpuTimes::scene). Zero without
    /// [`set_detailed_stats`](Self::set_detailed_stats).
    pub fn cloud_time(&self) -> std::time::Duration {
        self.renderer.cloud_time()
    }

    /// A sea or a lake; `None`, as at the start, is without. Stays in effect until
    /// changed; setting it anew in every frame costs nothing.
    /// `crates/engine/WATER.md` describes how to use it.
    pub fn set_water(&mut self, water: Option<Water>) {
        let state = self.scene.weather.sea_state;
        self.scene.water = water.map(|water| Water {
            sea_state: state.unwrap_or(water.sea_state),
            ..water
        });
    }

    pub fn water(&self) -> Option<&Water> {
        self.scene.water.as_ref()
    }

    /// Rain, wet ground and lightning; the default, as at the start, has none and
    /// costs nothing. Stays in effect until changed. `crates/engine/WEATHER.md`
    /// describes how to use it.
    pub fn set_weather(&mut self, weather: Weather) {
        self.scene.weather = weather;
    }

    pub fn weather(&self) -> &Weather {
        &self.scene.weather
    }

    /// Keeps the water out of a boat in this frame. `rim`: the points around its
    /// opening in order, in the model; [`boat_rim`](crate::boat_rim) finds them.
    /// Give it the transform that the boat is drawn with.
    pub fn keep_dry(&mut self, rim: &[crate::Vec3], transform: Mat4) {
        let corners = crate::water::lid(rim).map(|v| transform.transform_point3(v).to_array());
        self.scene.lids.extend(corners);
    }

    /// Something that floats and that waves hit, in this frame: foam goes around it,
    /// and its inside does not get wet. `shape`: in the model, see
    /// [`WaterObstacle::from_rim`](crate::WaterObstacle::from_rim). What never moves
    /// belongs in [`Water::obstacles`].
    pub fn water_obstacle(&mut self, shape: &crate::WaterObstacle, transform: Mat4) {
        self.scene.contacts.moving.push((*shape, transform));
    }

    /// Before the particles of this frame: waves throw some up.
    pub(crate) fn update_water_contacts(&mut self) {
        let (width, height) = self.viewport().into();
        let scene = &mut self.scene;
        let view = scene.camera.view_projection(width / height.max(1.0));
        let view = crate::render::Frustum::new(view);
        scene.contacts.update(
            scene.water.as_ref(),
            scene.grass.wind.direction,
            scene.grass.clock,
            (scene.camera.position, |at, radius| view.touches(at, radius)),
            &mut scene.particles,
        );
    }

    /// The waves of the [`set_water`](Self::set_water) with the wind of the scene:
    /// heights, and what a [`Floating`](crate::Floating) floats on. Ask it for the
    /// time [`water_clock`](Self::water_clock).
    pub fn water_waves(&self) -> Option<Waves> {
        let water = self.scene.water.as_ref()?;
        Some(water.waves(self.scene.grass.wind.direction))
    }

    /// The time in seconds at which the water is shown: [`Water::time`], or
    /// [`elapsed`](Self::elapsed).
    pub fn water_clock(&self) -> f64 {
        let water = self.scene.water.as_ref();
        water.and_then(|w| w.time).unwrap_or(self.elapsed)
    }

    /// Height of the water's surface at a place on the map, now.
    pub fn water_height_at(&self, x: f32, z: f32) -> Option<f32> {
        Some(self.water_waves()?.height_at(x, z, self.water_clock()))
    }

    /// How long the graphics device drew the water in one of the last frames: a
    /// part of [`GpuTimes::scene`](crate::GpuTimes::scene). Zero without
    /// [`set_detailed_stats`](Self::set_detailed_stats).
    pub fn water_time(&self) -> std::time::Duration {
        self.renderer.water_time()
    }

    /// How dark tones look while there is a [`set_night`](Self::set_night): paler
    /// and bluer, as at the start. [`NightLook::NONE`] switches it off. Stays in
    /// effect until changed.
    pub fn set_night_look(&mut self, look: NightLook) {
        self.scene.post.night = look.checked();
    }

    pub fn night_look(&self) -> NightLook {
        self.scene.post.night
    }

    /// Where a world position appears in the window.
    pub fn world_to_screen(&self, world: Vec3) -> Projected {
        self.scene.camera.world_to_screen(world, self.viewport())
    }

    /// The ray from the camera through a position in the window.
    pub fn screen_to_ray(&self, screen: Vec2) -> Ray {
        self.scene.camera.screen_to_ray(screen, self.viewport())
    }

    /// The ray under the mouse, `None` while it is outside the window.
    pub fn mouse_ray(&self) -> Option<Ray> {
        self.input().mouse_position().map(|p| self.screen_to_ray(p))
    }

    // --- Sound ------------------------------------------------------------

    /// Loads a `.wav` file. Works without an audio device too, so a missing
    /// or broken file is always noticed.
    pub fn load_sound(&self, path: impl AsRef<Path>) -> Result<Sound, SoundError> {
        Sound::load(path)
    }

    /// Plays sounds and music.
    pub fn audio(&mut self) -> &mut Audio {
        &mut self.audio
    }

    // --- Window and application ---------------------------------------------

    /// Saves the frame being built (or, outside `frame`, the next one),
    /// including the UI, as a PNG. Missing directories are created. The result
    /// arrives in [`App::screenshot_saved`](crate::App::screenshot_saved) a
    /// few frames later. Works while the window is covered, unfocused or
    /// minimized.
    ///
    /// egui needs one frame to measure a new window before showing it, so wait
    /// at least two frames after opening one.
    pub fn save_screenshot(&mut self, path: impl Into<PathBuf>) {
        self.screenshots.push(path.into());
    }

    /// Sends the pixels of the frame being built to `film`, a few frames later but
    /// always in order. The game waits while the channel is full.
    ///
    /// What is otherwise calculated over several frames (clouds, the light of the sky)
    /// is finished for this very moment first, by drawing it many times: slow, but
    /// nothing in the picture is left over from another one.
    pub fn film_frame(&mut self, film: SyncSender<FilmFrame>) {
        self.film = Some(film);
    }

    /// Ends the application after this frame. Screenshots already requested
    /// are still written and reported first.
    pub fn exit(&mut self) {
        self.exit = true;
    }

    pub fn set_window_title(&self, title: &str) {
        self.window.set_title(title);
    }

    /// Requests a new content size in physical pixels. Takes effect within a
    /// few frames; the system may limit it to the size of the screen.
    pub fn set_window_size(&self, width: u32, height: u32) {
        let _ = self
            .window
            .request_inner_size(PhysicalSize::new(width.max(1), height.max(1)));
    }

    /// Without a border over the whole monitor that the window is on, or back to a window.
    /// Starts as [`AppConfig::fullscreen`](crate::AppConfig::fullscreen).
    pub fn set_fullscreen(&self, fullscreen: bool) {
        let wanted = fullscreen.then_some(winit::window::Fullscreen::Borderless(None));
        self.window.set_fullscreen(wanted);
    }

    // --- Engine internals ---------------------------------------------------

    pub(crate) fn window(&self) -> &Arc<Window> {
        &self.window
    }

    pub(crate) fn finished_screenshots(&mut self) -> Vec<ScreenshotDone> {
        self.renderer.finished_screenshots()
    }

    /// Call after egui has received the frame's input.
    pub(crate) fn update_ui_focus(&mut self) {
        self.ui_focus
            .update(&self.egui, &self.frame_input, self.cursor_captured);
    }
}

/// The flash of a frame after one more was asked for: the stronger of the two
/// with its own colour, never a mixture. Numbers that are none change nothing.
fn stronger_flash(so_far: [f32; 4], color: Color, amount: f32) -> [f32; 4] {
    let [r, g, b, _] = color.to_array();
    let sound = [r, g, b, amount].iter().all(|part| part.is_finite());
    if !sound || amount.clamp(0.0, 1.0) <= so_far[3] {
        return so_far;
    }
    [r, g, b, amount].map(|part| part.clamp(0.0, 1.0))
}

#[cfg(test)]
mod flash_tests {
    use super::{stronger_flash, Color};

    #[test]
    fn of_several_flashes_in_a_frame_the_strongest_counts_with_its_colour() {
        let none = [0.0; 4];
        let red = stronger_flash(none, Color::linear(1.0, 0.0, 0.0), 0.4);
        assert_eq!(red, [1.0, 0.0, 0.0, 0.4]);
        // A weaker one changes nothing, a stronger one takes over entirely.
        assert_eq!(stronger_flash(red, Color::WHITE, 0.3), red);
        let white = stronger_flash(red, Color::WHITE, 0.9);
        assert_eq!(white, [1.0, 1.0, 1.0, 0.9]);
        // It is a colour of the screen and a part of the picture: nothing
        // beyond 1, and nothing of what is no number.
        let bright = stronger_flash(none, Color::linear(8.0, -1.0, 0.5), 7.0);
        assert_eq!(bright, [1.0, 0.0, 0.5, 1.0]);
        assert_eq!(stronger_flash(red, Color::WHITE, f32::NAN), red);
        assert_eq!(
            stronger_flash(red, Color::linear(f32::NAN, 1.0, 1.0), 1.0),
            red
        );
        assert_eq!(stronger_flash(none, Color::WHITE, 0.0), none);
        assert_eq!(stronger_flash(none, Color::WHITE, -2.0), none);
    }
}
