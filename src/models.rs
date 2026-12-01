use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

pub const MAX_PAGE: u16 = 1_000;
pub const MAX_LIST_LIMIT: usize = 200;
pub const DEFAULT_LIST_LIMIT: usize = 20;
pub const MAX_KEYWORD_LENGTH: usize = 1_000;
const MAX_ANNOTATION_TEXT_LENGTH: usize = 16_000;
const MAX_HIGHLIGHT_RECTS: usize = 1_000;
const MAX_FREEHAND_POINTS: usize = 8_000;

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationType {
    Highlight,
    Freehand,
    TextNote,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Annotation {
    pub id: Uuid,
    pub page_number: u16,
    #[serde(rename = "type")]
    pub kind: AnnotationType,
    pub color: String,
    pub opacity: f64,
    pub payload: Value,
    pub created_at: String,
    pub updated_at: String,
}

impl Annotation {
    pub fn matches_keyword(&self, keyword: &str) -> bool {
        let fields: &[&str] = match self.kind {
            AnnotationType::Highlight => &["selectedText", "comment"],
            AnnotationType::TextNote => &["content"],
            AnnotationType::Freehand => &[],
        };
        fields.iter().any(|field| {
            self.payload[*field]
                .as_str()
                .is_some_and(|text| text.to_lowercase().contains(keyword))
        })
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub total_annotations: usize,
    pub annotated_page_count: usize,
    pub pages: BTreeMap<u16, PageCounts>,
    pub synced_at: String,
}

#[derive(Deserialize, Serialize)]
pub struct PageCounts {
    pub total: usize,
    pub highlights: usize,
    pub freehands: usize,
    pub notes: usize,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageItems {
    pub items: Vec<Annotation>,
    pub synced_at: String,
}

#[derive(Deserialize)]
pub struct Item {
    pub item: Annotation,
}

#[derive(Deserialize, Serialize)]
pub struct AuthState {
    pub authenticated: bool,
    pub role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FindParams {
    /// PDF 页码，1 起算。省略时查询所有有批注的页。
    #[schemars(length(min = 1, max = MAX_PAGE))]
    pub pages: Option<Vec<u16>>,
    #[serde(rename = "type")]
    pub kind: Option<AnnotationType>,
    /// 在文字便签、高亮选中文本和高亮评语中搜索，忽略大小写。
    #[schemars(length(min = 1, max = MAX_KEYWORD_LENGTH))]
    pub keyword: Option<String>,
    /// 本次最多返回的批注数。
    #[schemars(default = "default_list_limit", range(min = 1, max = MAX_LIST_LIMIT))]
    pub limit: Option<usize>,
    /// 从上一页结果的 nextOffset 继续，默认值为 0。
    pub offset: Option<usize>,
}

fn default_list_limit() -> Option<usize> {
    Some(DEFAULT_LIST_LIMIT)
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GetParams {
    pub id: Uuid,
    /// 已知时可提供 PDF 页码，缩小查找范围。
    #[schemars(range(min = 1, max = MAX_PAGE))]
    pub page_number: Option<u16>,
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateParams<P> {
    /// PDF 页码（1 起算）。现有教材的正文 p.1 对应 PDF 第 10 页。
    #[schemars(range(min = 1, max = MAX_PAGE))]
    pub page_number: u16,
    /// CSS 颜色，例如 #f59e0b。省略时使用后端的类型默认色。
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 3, max = 32))]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 0.1, max = 1.0))]
    pub opacity: Option<f64>,
    pub payload: P,
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Rect {
    #[schemars(range(min = 0.0, max = 1.0))]
    pub x: f64,
    #[schemars(range(min = 0.0, max = 1.0))]
    pub y: f64,
    #[schemars(range(min = 0.0, max = 1.0))]
    pub w: f64,
    #[schemars(range(min = 0.0, max = 1.0))]
    pub h: f64,
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Highlight {
    /// PDF 页面上的高亮矩形，使用 0 到 1 的归一化坐标，原点是左上角。
    #[schemars(length(min = 1, max = MAX_HIGHLIGHT_RECTS))]
    pub rects: Vec<Rect>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(length(max = MAX_ANNOTATION_TEXT_LENGTH))]
    pub selected_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(length(max = MAX_ANNOTATION_TEXT_LENGTH))]
    pub comment: Option<String>,
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Freehand {
    /// 由 [x, y] 组成的笔迹点；坐标从 PDF 左上角起算，范围 0 到 1。
    #[schemars(length(min = 2, max = MAX_FREEHAND_POINTS))]
    pub points: Vec<[f64; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 0.002, max = 0.08))]
    pub stroke_width: Option<f64>,
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NoteVariant {
    Inline,
    Pin,
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BackgroundStyle {
    Tinted,
    Solid,
    Transparent,
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TextNote {
    /// 从 PDF 左边缘起算的比例，范围 0 到 1。
    #[schemars(range(min = 0.0, max = 1.0))]
    pub x: f64,
    /// 从 PDF 顶边起算的比例，范围 0 到 1。
    #[schemars(range(min = 0.0, max = 1.0))]
    pub y: f64,
    #[schemars(length(min = 1, max = MAX_ANNOTATION_TEXT_LENGTH))]
    pub content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 0.08, max = 0.85))]
    pub width: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 10, max = 36))]
    pub font_size: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant: Option<NoteVariant>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bg_style: Option<BackgroundStyle>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(length(max = 32))]
    pub text_color: Option<String>,
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum AnnotationPayload {
    Highlight(Highlight),
    Freehand(Freehand),
    TextNote(TextNote),
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateParams {
    #[serde(skip_serializing)]
    pub id: Uuid,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 3, max = 32))]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 0.1, max = 1.0))]
    pub opacity: Option<f64>,
    /// 完整的同类型内容。只改颜色或透明度时可省略。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub payload: Option<AnnotationPayload>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteParams {
    pub id: Uuid,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClearPageParams {
    #[schemars(range(min = 1, max = MAX_PAGE))]
    pub page_number: u16,
    /// 只有老师明确要求删除该 PDF 页的全部批注时才传 true。
    pub confirm: bool,
}
