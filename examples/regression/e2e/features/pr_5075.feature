@check_pr_5075
Feature: Check that PR 5075 does not regress

	Scenario: <Routes> holds the previous page until the child of a new layout has loaded
		Given I load the path /5075/links
		When I wait 500ms
		And I select the link page
		And I wait 200ms
		Then I see is_routing has the text true
		And I see result has the text home
		And I see the path is /5075/links
		When I click the button release-page
		And I wait 200ms
		Then I see result has the text page
		And I see layout has the text layout
		And I see is_routing has the text false
		And I see the path is /5075/links/layout/page

	Scenario: <Routes> shows the newest child of a new layout that is still loading
		Given I load the path /5075/links
		When I wait 500ms
		And I select the link page
		And I wait 200ms
		And I select the link other
		And I wait 200ms
		And I click the button release-page
		And I wait 200ms
		Then I see is_routing has the text true
		And I see result has the text home
		And I see the path is /5075/links
		When I click the button release-other
		And I wait 200ms
		Then I see result has the text other
		And I see is_routing has the text false
		And I see the path is /5075/links/layout/other
